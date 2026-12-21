//! Real-time waveform HUD during recording.
//!
//! Wayland overlay (`wlr-layer-shell-unstable-v1`) with SHM buffers drawn by
//! software on its own thread; no GTK or graphics toolkit.

mod layer_shell {
    use wayland_client;
    use wayland_client::protocol::*;
    use wayland_protocols::xdg::shell::client::xdg_popup;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        use wayland_protocols::xdg::shell::client::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/wlr-layer-shell-unstable-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/wlr-layer-shell-unstable-v1.xml");
}

use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use font8x8::{BASIC_FONTS, LATIN_FONTS, UnicodeFonts};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_output, wl_region, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};

use crate::config::{HudConfig, HudPosition};
use layer_shell::zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1};
use layer_shell::zwlr_layer_surface_v1::{
    Anchor, Event as LayerEvent, KeyboardInteractivity, ZwlrLayerSurfaceV1,
};

/// ~30 fps.
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const HUD_NAMESPACE: &str = "palique-hud";

/// True if the HUD is enabled in the config and was not disabled for development.
pub fn enabled(cfg: &HudConfig) -> bool {
    cfg.enabled && std::env::var_os("PALIQUE_NO_HUD").is_none()
}

/// HUD thread in progress; dropping it or calling `stop` hides it.
pub struct Hud {
    stop: Option<Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl Hud {
    pub fn stop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for Hud {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts the HUD on its own thread. Wayland errors are only logged.
/// `preview` optionally carries the pending streaming text (empty clears it).
pub fn spawn(
    cfg: HudConfig,
    levels: Receiver<f32>,
    preview: Option<Receiver<String>>,
) -> Option<Hud> {
    if !enabled(&cfg) {
        return None;
    }
    let (stop_tx, stop_rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        if let Err(e) = run(&cfg, levels, preview, stop_rx) {
            eprintln!("palique: warning: could not show the HUD: {e}");
        }
    });
    Some(Hud {
        stop: Some(stop_tx),
        handle: Some(handle),
    })
}

/// Normalized level history (0..1) with smoothing and automatic gain.
struct Waveform {
    history: Vec<f32>,
    peak: f32,
    smooth: f32,
}

impl Waveform {
    const NOISE_FLOOR: f32 = 0.004;
    const MIN_PEAK: f32 = 0.012;
    const INITIAL_PEAK: f32 = 0.03;

    fn new(bars: usize) -> Self {
        let bars = bars.max(1);
        Self {
            history: vec![0.0; bars],
            peak: Self::INITIAL_PEAK,
            smooth: 0.0,
        }
    }

    fn tick(&mut self, rms: f32) {
        let signal = (rms.max(0.0) - Self::NOISE_FLOOR).max(0.0);
        if signal > self.peak {
            self.peak += (signal - self.peak) * 0.5;
        } else {
            self.peak = (self.peak * 0.99).max(Self::MIN_PEAK);
        }
        let target = if signal > 0.0 {
            (signal / self.peak).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let factor = if target > self.smooth { 0.6 } else { 0.25 };
        self.smooth += (target - self.smooth) * factor;
        if self.smooth < 0.0005 {
            self.smooth = 0.0;
        }
        let display = self.smooth.sqrt().clamp(0.0, 1.0);
        self.history.remove(0);
        self.history.push(display);
    }

    fn levels(&self) -> &[f32] {
        &self.history
    }
}

struct OutputInfo {
    name: Option<String>,
    scale: i32,
}

struct ShmArea {
    ptr: *mut u8,
    len: usize,
    fd: OwnedFd,
}

impl ShmArea {
    fn new(len: usize) -> Result<Self, String> {
        if len == 0 || len > i32::MAX as usize {
            return Err("invalid SHM buffer size".into());
        }
        let fd = unsafe {
            let raw = libc::memfd_create(c"palique-hud".as_ptr(), libc::MFD_CLOEXEC);
            if raw < 0 {
                return Err(format!("memfd_create: {}", std::io::Error::last_os_error()));
            }
            OwnedFd::from_raw_fd(raw)
        };
        if unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) } != 0 {
            return Err(format!("ftruncate: {}", std::io::Error::last_os_error()));
        }
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(format!("mmap: {}", std::io::Error::last_os_error()));
        }
        Ok(Self {
            ptr: ptr as *mut u8,
            len,
            fd,
        })
    }
}

impl Drop for ShmArea {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr as *mut libc::c_void, self.len);
        }
    }
}

struct HudBuffer {
    proxy: wl_buffer::WlBuffer,
    offset: usize,
    busy: bool,
}

struct HudSurface {
    surface: wl_surface::WlSurface,
    _layer_surface: ZwlrLayerSurfaceV1,
    scale: i32,
    phys_w: u32,
    phys_h: u32,
    stride: usize,
    area: ShmArea,
    buffers: [HudBuffer; 2],
    configured: bool,
    closed: bool,
}

struct State {
    outputs: Vec<OutputInfo>,
    output_proxies: Vec<wl_output::WlOutput>,
    surfaces: Vec<HudSurface>,
}

impl State {
    fn new() -> Self {
        Self {
            outputs: Vec::new(),
            output_proxies: Vec::new(),
            surfaces: Vec::new(),
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _proxy: &wl_output::WlOutput,
        event: wl_output::Event,
        data: &usize,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_output::Event::Name { name } => {
                if let Some(output) = state.outputs.get_mut(*data) {
                    output.name = Some(name);
                }
            }
            wl_output::Event::Scale { factor } => {
                if let Some(output) = state.outputs.get_mut(*data)
                    && factor > 0
                {
                    output.scale = factor;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, (usize, usize)> for State {
    fn event(
        state: &mut Self,
        _proxy: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        data: &(usize, usize),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_buffer::Event::Release)
            && let Some(surface) = state.surfaces.get_mut(data.0)
            && let Some(buffer) = surface.buffers.get_mut(data.1)
        {
            buffer.busy = false;
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, usize> for State {
    fn event(
        state: &mut Self,
        proxy: &ZwlrLayerSurfaceV1,
        event: LayerEvent,
        data: &usize,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            LayerEvent::Configure {
                serial,
                width: _,
                height: _,
            } => {
                proxy.ack_configure(serial);
                if let Some(surface) = state.surfaces.get_mut(*data) {
                    surface.configured = true;
                }
            }
            LayerEvent::Closed => {
                if let Some(surface) = state.surfaces.get_mut(*data) {
                    surface.closed = true;
                }
            }
        }
    }
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore layer_shell::zwlr_layer_shell_v1::ZwlrLayerShellV1);

fn anchor_and_margins(position: HudPosition, margin: u32) -> (Anchor, i32, i32, i32, i32) {
    let m = margin.min(i32::MAX as u32) as i32;
    match position {
        HudPosition::TopLeft => (Anchor::Top | Anchor::Left, m, 0, 0, m),
        HudPosition::TopCenter => (Anchor::Top, m, 0, 0, 0),
        HudPosition::TopRight => (Anchor::Top | Anchor::Right, m, m, 0, 0),
        HudPosition::CenterLeft => (Anchor::Left, 0, 0, 0, m),
        HudPosition::Center => (Anchor::empty(), 0, 0, 0, 0),
        HudPosition::CenterRight => (Anchor::Right, 0, m, 0, 0),
        HudPosition::BottomLeft => (Anchor::Bottom | Anchor::Left, 0, 0, m, m),
        HudPosition::BottomCenter => (Anchor::Bottom, 0, 0, m, 0),
        HudPosition::BottomRight => (Anchor::Bottom | Anchor::Right, 0, m, m, 0),
    }
}

fn run(
    cfg: &HudConfig,
    levels: Receiver<f32>,
    preview: Option<Receiver<String>>,
    stop: Receiver<()>,
) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland connection: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)
        .map_err(|e| format!("could not initialize Wayland: {e}"))?;
    let qh = queue.handle();

    let compositor: wl_compositor::WlCompositor = globals
        .bind(&qh, 1..=4, ())
        .map_err(|_| "the compositor does not expose wl_compositor".to_string())?;
    let shm: wl_shm::WlShm = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "the compositor does not expose wl_shm".to_string())?;
    let shell: ZwlrLayerShellV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "the compositor does not support wlr-layer-shell-unstable-v1".to_string())?;

    let mut state = State::new();
    let output_globals: Vec<_> = globals
        .contents()
        .clone_list()
        .into_iter()
        .filter(|g| g.interface == "wl_output")
        .collect();
    for (idx, global) in output_globals.iter().enumerate() {
        let version = global.version.min(4);
        let proxy =
            globals
                .registry()
                .bind::<wl_output::WlOutput, _, _>(global.name, version, &qh, idx);
        state.outputs.push(OutputInfo {
            name: None,
            scale: 1,
        });
        state.output_proxies.push(proxy);
    }
    if state.outputs.is_empty() {
        return Err("the compositor does not expose any output (wl_output)".into());
    }
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("Wayland error while querying outputs: {e}"))?;

    let wanted = cfg.monitor.trim();
    let mut selected: Vec<usize> = (0..state.outputs.len())
        .filter(|&i| wanted.is_empty() || state.outputs[i].name.as_deref() == Some(wanted))
        .collect();
    if selected.is_empty() && !wanted.is_empty() {
        eprintln!(
            "palique: warning: monitor {:?} not found; showing the HUD on all monitors",
            wanted
        );
        selected = (0..state.outputs.len()).collect();
    }

    let compositor_version = compositor.version();
    for &output_index in &selected {
        let output_proxy = state.output_proxies[output_index].clone();
        let scale = if compositor_version >= 3 {
            state.outputs[output_index].scale.max(1)
        } else {
            1
        };
        let surface_index = state.surfaces.len();
        let surface = compositor.create_surface(&qh, ());
        let layer_surface = shell.get_layer_surface(
            &surface,
            Some(&output_proxy),
            Layer::Overlay,
            HUD_NAMESPACE.to_string(),
            &qh,
            surface_index,
        );
        let (anchor, top, right, bottom, left) = anchor_and_margins(cfg.position, cfg.margin);
        layer_surface.set_anchor(anchor);
        layer_surface.set_size(cfg.width, cfg.height);
        layer_surface.set_exclusive_zone(0);
        layer_surface.set_margin(top, right, bottom, left);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        let empty_region = compositor.create_region(&qh, ());
        surface.set_input_region(Some(&empty_region));
        empty_region.destroy();
        if compositor_version >= 3 {
            surface.set_buffer_scale(scale);
        }

        let phys_w = cfg.width * scale as u32;
        let phys_h = cfg.height * scale as u32;
        let stride = phys_w as usize * 4;
        let slot_len = stride * phys_h as usize;
        let area = ShmArea::new(slot_len * 2)?;
        let pool = shm.create_pool(area.fd.as_fd(), (slot_len * 2) as i32, &qh, ());
        let proxy0 = pool.create_buffer(
            0,
            phys_w as i32,
            phys_h as i32,
            stride as i32,
            wl_shm::Format::Argb8888,
            &qh,
            (surface_index, 0),
        );
        let proxy1 = pool.create_buffer(
            slot_len as i32,
            phys_w as i32,
            phys_h as i32,
            stride as i32,
            wl_shm::Format::Argb8888,
            &qh,
            (surface_index, 1),
        );
        pool.destroy();
        surface.commit();
        state.surfaces.push(HudSurface {
            surface,
            _layer_surface: layer_surface,
            scale,
            phys_w,
            phys_h,
            stride,
            area,
            buffers: [
                HudBuffer {
                    proxy: proxy0,
                    offset: 0,
                    busy: false,
                },
                HudBuffer {
                    proxy: proxy1,
                    offset: slot_len,
                    busy: false,
                },
            ],
            configured: false,
            closed: false,
        });
    }

    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("Wayland error while configuring the HUD: {e}"))?;

    let mut waveform = Waveform::new(cfg.bars as usize);
    let bar_rgb = cfg.bar_rgb();
    let bg_rgb = cfg.background_rgb();
    let mut next_tick = Instant::now();
    let mut pending_rms = 0.0f32;
    let mut has_pending = false;
    let mut preview_text = String::new();

    loop {
        match stop.try_recv() {
            Ok(()) | Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }
        queue
            .flush()
            .map_err(|e| format!("Wayland error while sending requests: {e}"))?;
        queue
            .dispatch_pending(&mut state)
            .map_err(|e| format!("Wayland error: {e}"))?;

        while let Ok(rms) = levels.try_recv() {
            if !has_pending || rms > pending_rms {
                pending_rms = rms;
            }
            has_pending = true;
        }
        if let Some(preview) = &preview {
            while let Ok(text) = preview.try_recv() {
                preview_text = text;
            }
        }

        let now = Instant::now();
        if now >= next_tick {
            let rms = if has_pending { pending_rms } else { 0.0 };
            has_pending = false;
            pending_rms = 0.0;
            waveform.tick(rms);
            let levels = waveform.levels();
            for surface in &mut state.surfaces {
                draw_surface(surface, cfg, bar_rgb, bg_rgb, levels, &preview_text);
            }
            next_tick = now + FRAME_INTERVAL;
        }

        let timeout = next_tick.saturating_duration_since(Instant::now());
        let timeout_ms = timeout.as_millis().clamp(1, 50) as i32;
        let Some(guard) = queue.prepare_read() else {
            thread::sleep(Duration::from_millis(1));
            continue;
        };
        let mut pfd = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if ready > 0 && (pfd.revents & libc::POLLIN) != 0 {
            guard
                .read()
                .map_err(|e| format!("Wayland error while reading events: {e}"))?;
        }
    }
    Ok(())
}

fn draw_surface(
    surface: &mut HudSurface,
    cfg: &HudConfig,
    bar_rgb: [u8; 3],
    bg_rgb: [u8; 3],
    levels: &[f32],
    pending_text: &str,
) {
    if !surface.configured || surface.closed {
        return;
    }
    debug_assert_eq!(
        surface.stride * surface.phys_h as usize,
        surface.phys_w as usize * surface.phys_h as usize * 4
    );
    let Some(slot) = surface.buffers.iter().position(|b| !b.busy) else {
        return;
    };
    let offset = surface.buffers[slot].offset;
    let buf_len = surface.stride * surface.phys_h as usize;
    {
        let slice =
            unsafe { std::slice::from_raw_parts_mut(surface.area.ptr.add(offset), buf_len) };
        render_frame(
            slice,
            cfg.width,
            cfg.height,
            surface.scale,
            bar_rgb,
            bg_rgb,
            cfg.background_opacity,
            levels,
            pending_text,
        );
    }
    surface.buffers[slot].busy = true;
    let proxy = surface.buffers[slot].proxy.clone();
    surface.surface.attach(Some(&proxy), 0, 0);
    surface
        .surface
        .damage(0, 0, cfg.width as i32, cfg.height as i32);
    surface.surface.commit();
}

fn rounded_rect_coverage(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = (x1 - x0) * 0.5;
    let hy = (y1 - y0) * 0.5;
    let radius = radius.min(hx).min(hy).max(0.0);
    let qx = (px - cx).abs() - hx + radius;
    let qy = (py - cy).abs() - hy + radius;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    let sdf = outside + inside - radius;
    (0.5 - sdf).clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
fn render_frame(
    out: &mut [u8],
    logical_w: u32,
    logical_h: u32,
    scale: i32,
    bar_rgb: [u8; 3],
    bg_rgb: [u8; 3],
    bg_opacity: f32,
    levels: &[f32],
    pending_text: &str,
) {
    let scale_i = scale.max(1) as usize;
    let scale = scale_i as f32;
    let pw = (logical_w as f32 * scale).round() as usize;
    let ph = (logical_h as f32 * scale).round() as usize;
    let len = pw * ph * 4;
    if out.len() < len || pw == 0 || ph == 0 {
        return;
    }
    let out = &mut out[..len];
    out.fill(0);

    let opacity = bg_opacity.clamp(0.0, 1.0);
    if opacity > 0.0 {
        let radius = (logical_h as f32 * 0.5).min(logical_w as f32 * 0.5) * scale;
        let bg_r = bg_rgb[0] as f32 / 255.0;
        let bg_g = bg_rgb[1] as f32 / 255.0;
        let bg_b = bg_rgb[2] as f32 / 255.0;
        for y in 0..ph {
            let py = y as f32 + 0.5;
            for x in 0..pw {
                let px = x as f32 + 0.5;
                let cov = rounded_rect_coverage(px, py, 0.0, 0.0, pw as f32, ph as f32, radius);
                if cov <= 0.0 {
                    continue;
                }
                let a = opacity * cov;
                let idx = (y * pw + x) * 4;
                out[idx] = (bg_b * a * 255.0).round().clamp(0.0, 255.0) as u8;
                out[idx + 1] = (bg_g * a * 255.0).round().clamp(0.0, 255.0) as u8;
                out[idx + 2] = (bg_r * a * 255.0).round().clamp(0.0, 255.0) as u8;
                out[idx + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    let pending = pending_text.trim();
    let show_text = !pending.is_empty();
    // Reserve the bottom strip for the pending text while streaming.
    let font_logical_px = if logical_h >= 48 { 2usize } else { 1usize };
    let glyph_px = font_logical_px * scale_i;
    let text_pad_bottom_logical = (logical_h as f32 * 0.08).clamp(2.0, 8.0);
    let text_reserved = if show_text {
        8 * glyph_px + ((text_pad_bottom_logical + 3.0) * scale).round() as usize
    } else {
        0
    };
    let wave_ph = ph.saturating_sub(text_reserved).max(1);
    let wave_logical_h = wave_ph as f32 / scale;

    if !levels.is_empty() && wave_ph > 0 {
        let w = logical_w as f32;
        let pad_x = (w * 0.05).clamp(8.0, 40.0);
        let max_bar_h = (wave_logical_h * 0.62).clamp(1.0, wave_logical_h);
        let min_bar_h = 4.0_f32.min(max_bar_h);
        let avail_w = (w - 2.0 * pad_x).max(1.0);
        let mut n = levels.len() as f32;
        let mut gap = 2.0_f32;
        if (n - 1.0) * gap + n > avail_w {
            gap = 1.0;
            let max_n = ((avail_w + gap) / (1.0 + gap)).floor().max(1.0);
            n = n.min(max_n);
        }
        let shown_count = (n.floor() as usize).max(1).min(levels.len());
        let n = shown_count as f32;
        let bar_w = ((avail_w - gap * (n - 1.0)) / n).max(0.5);
        let total_w = n * bar_w + (n - 1.0) * gap;
        let start_x = pad_x + (avail_w - total_w) * 0.5;
        let shown = &levels[levels.len() - shown_count..];
        let bar_r = bar_rgb[0] as f32 / 255.0;
        let bar_g = bar_rgb[1] as f32 / 255.0;
        let bar_b = bar_rgb[2] as f32 / 255.0;

        for (j, &level) in shown.iter().enumerate() {
            let level = level.clamp(0.0, 1.0);
            let bar_h = min_bar_h + level * (max_bar_h - min_bar_h);
            let x0 = (start_x + j as f32 * (bar_w + gap)) * scale;
            let x1 = x0 + bar_w * scale;
            let y_center = wave_ph as f32 * 0.5;
            let half_h = bar_h * scale * 0.5;
            let y0 = y_center - half_h;
            let y1 = y_center + half_h;
            let radius = ((x1 - x0) * 0.5).min(half_h).max(0.0);
            let xs = (x0.floor().max(0.0) as usize).min(pw);
            let xe = (x1.ceil().max(0.0) as usize).min(pw);
            let ys = (y0.floor().max(0.0) as usize).min(wave_ph);
            let ye = (y1.ceil().max(0.0) as usize).min(wave_ph);
            for y in ys..ye {
                let py = y as f32 + 0.5;
                for x in xs..xe {
                    let px = x as f32 + 0.5;
                    let cov = rounded_rect_coverage(px, py, x0, y0, x1, y1, radius);
                    if cov <= 0.0 {
                        continue;
                    }
                    let idx = (y * pw + x) * 4;
                    let dst_b = out[idx] as f32 / 255.0;
                    let dst_g = out[idx + 1] as f32 / 255.0;
                    let dst_r = out[idx + 2] as f32 / 255.0;
                    let dst_a = out[idx + 3] as f32 / 255.0;
                    let inv = 1.0 - cov;
                    let nb = bar_b * cov + dst_b * inv;
                    let ng = bar_g * cov + dst_g * inv;
                    let nr = bar_r * cov + dst_r * inv;
                    let na = cov + dst_a * inv;
                    out[idx] = (nb * 255.0).round().clamp(0.0, 255.0) as u8;
                    out[idx + 1] = (ng * 255.0).round().clamp(0.0, 255.0) as u8;
                    out[idx + 2] = (nr * 255.0).round().clamp(0.0, 255.0) as u8;
                    out[idx + 3] = (na * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    if show_text && wave_ph < ph {
        draw_pending_text(
            out,
            pw,
            ph,
            scale,
            pending,
            glyph_px,
            text_pad_bottom_logical,
        );
    }
}

/// Draws `text` centered in the bottom strip using the 8x8 bitmap font.
/// Long text is truncated at the start ("...tail") so the newest words stay visible.
fn draw_pending_text(
    out: &mut [u8],
    pw: usize,
    ph: usize,
    scale: f32,
    text: &str,
    glyph_px: usize,
    pad_bottom_logical: f32,
) {
    let glyph_w = 8 * glyph_px;
    let glyph_h = 8 * glyph_px;
    let pad_x = (pw as f32 / scale * 0.05).clamp(8.0, 40.0) * scale;
    let pad_x = pad_x.min(pw as f32 * 0.5);
    let avail_w = pw.saturating_sub(2 * pad_x as usize).max(glyph_w);
    let max_cols = (avail_w / glyph_w).max(1);
    let chars: Vec<char> = text.chars().collect();
    let display: Vec<char> = if chars.len() > max_cols {
        let tail = max_cols.saturating_sub(3);
        let mut v = Vec::with_capacity(max_cols);
        if tail > 0 {
            v.extend(std::iter::repeat_n('.', 3));
            v.extend_from_slice(&chars[chars.len() - tail..]);
        } else {
            v.extend_from_slice(&chars[chars.len() - max_cols..]);
        }
        v
    } else {
        chars
    };
    let text_w = display.len() * glyph_w;
    let x_start = pw.saturating_sub(text_w) / 2;
    let bottom_pad = (pad_bottom_logical * scale).round() as usize;
    let y_start = ph.saturating_sub(glyph_h + bottom_pad);
    for (ci, ch) in display.iter().enumerate() {
        let glyph = LATIN_FONTS
            .get(*ch)
            .or_else(|| BASIC_FONTS.get(*ch))
            .or_else(|| BASIC_FONTS.get('?'));
        let Some(rows) = glyph else { continue };
        for (row, bits) in rows.iter().enumerate() {
            for col in 0..8 {
                if (bits >> col) & 1 == 0 {
                    continue;
                }
                let x0 = x_start + ci * glyph_w + col * glyph_px;
                let y0 = y_start + row * glyph_px;
                for dy in 0..glyph_px {
                    let y = y0 + dy;
                    if y >= ph {
                        continue;
                    }
                    for dx in 0..glyph_px {
                        let x = x0 + dx;
                        if x >= pw {
                            continue;
                        }
                        let idx = (y * pw + x) * 4;
                        out[idx] = 255;
                        out[idx + 1] = 255;
                        out[idx + 2] = 255;
                        out[idx + 3] = 255;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_scrolls_reacts_and_auto_gains() {
        let mut waveform = Waveform::new(4);
        for _ in 0..4 {
            waveform.tick(0.0);
        }
        assert!(waveform.levels().iter().all(|&v| v == 0.0));

        waveform.tick(0.2);
        let loud = waveform.levels()[3];
        assert!(loud > 0.5);
        waveform.tick(0.0);
        assert_eq!(waveform.levels()[2], loud);
        assert!(waveform.levels()[3] < loud);
        for _ in 0..40 {
            waveform.tick(0.0);
        }
        assert_eq!(waveform.levels().len(), 4);
        assert!(waveform.levels().iter().all(|&v| v == 0.0));

        // Low sustained voice: automatic gain eventually shows it.
        let mut quiet = Waveform::new(8);
        for _ in 0..400 {
            quiet.tick(0.02);
        }
        assert!(quiet.levels().iter().all(|&v| v > 0.5));

        // Noise below the threshold: not amplified.
        let mut noise = Waveform::new(4);
        for _ in 0..200 {
            noise.tick(0.002);
        }
        assert!(noise.levels().iter().all(|&v| v == 0.0));
    }

    #[test]
    fn anchors_apply_margin_only_on_anchored_edges() {
        let (anchor, top, right, bottom, left) = anchor_and_margins(HudPosition::BottomCenter, 48);
        assert_eq!(anchor, Anchor::Bottom);
        assert_eq!((top, right, bottom, left), (0, 0, 48, 0));

        let (anchor, top, right, bottom, left) = anchor_and_margins(HudPosition::Center, 48);
        assert_eq!(anchor, Anchor::empty());
        assert_eq!((top, right, bottom, left), (0, 0, 0, 0));

        let (anchor, top, right, bottom, left) = anchor_and_margins(HudPosition::TopRight, 10);
        assert_eq!(anchor, Anchor::Top | Anchor::Right);
        assert_eq!((top, right, bottom, left), (10, 10, 0, 0));

        let (anchor, top, right, bottom, left) = anchor_and_margins(HudPosition::BottomLeft, 7);
        assert_eq!(anchor, Anchor::Bottom | Anchor::Left);
        assert_eq!((top, right, bottom, left), (0, 0, 7, 7));
    }

    #[test]
    fn renders_pill_background_and_bars() {
        let mut buf = vec![0u8; 320 * 64 * 4];
        render_frame(
            &mut buf,
            320,
            64,
            1,
            [0xE5, 0x48, 0x4D],
            [0x00, 0x00, 0x00],
            0.7,
            &[0.0; 36],
            "",
        );
        // Corner outside the rounded pill: transparent.
        assert_eq!(buf[3], 0);
        // Inside the background, above the bars: 70% black.
        let idx = (2 * 320 + 160) * 4;
        assert_eq!(buf[idx + 3], 179);
        assert_eq!(&buf[idx..idx + 3], &[0, 0, 0]);
        // Bars (minimum height) use the configured color.
        assert!(buf.chunks_exact(4).any(|px| px == [0x4D, 0x48, 0xE5, 0xFF]));
    }

    #[test]
    fn renders_with_scale_and_custom_colors() {
        let mut buf = vec![0u8; 120 * 24 * 4 * 4];
        render_frame(
            &mut buf,
            120,
            24,
            2,
            [0x00, 0xFF, 0x00],
            [0x00, 0x00, 0xFF],
            1.0,
            &[1.0; 8],
            "",
        );
        assert!(buf.chunks_exact(4).any(|px| px == [0xFF, 0x00, 0x00, 0xFF]));
        assert!(buf.chunks_exact(4).any(|px| px == [0x00, 0xFF, 0x00, 0xFF]));
    }

    #[test]
    fn narrow_hud_limits_bars_to_available_space() {
        let mut buf = vec![0u8; 120 * 24 * 4];
        render_frame(
            &mut buf,
            120,
            24,
            1,
            [0xFF, 0xFF, 0xFF],
            [0x00, 0x00, 0x00],
            0.5,
            &[1.0; 128],
            "",
        );
        assert!(buf.chunks_exact(4).any(|px| px == [0xFF, 0xFF, 0xFF, 0xFF]));
    }

    #[test]
    fn renders_pending_text_in_bottom_strip() {
        let mut buf = vec![0u8; 320 * 64 * 4];
        render_frame(
            &mut buf,
            320,
            64,
            1,
            [0xE5, 0x48, 0x4D],
            [0x00, 0x00, 0x00],
            0.7,
            &[0.0; 36],
            "hola mundo",
        );
        // White text pixels appear in the bottom strip (below the waveform area).
        let white_in_bottom = (40..64).any(|y| {
            buf[y * 320 * 4..(y + 1) * 320 * 4]
                .chunks_exact(4)
                .any(|px| px == [255, 255, 255, 255])
        });
        assert!(white_in_bottom);
        // The waveform colors remain present at the top.
        assert!(buf.chunks_exact(4).any(|px| px == [0x4D, 0x48, 0xE5, 0xFF]));

        // Very long pending text is truncated without panicking.
        let mut buf = vec![0u8; 120 * 24 * 4];
        render_frame(
            &mut buf,
            120,
            24,
            1,
            [0xFF, 0xFF, 0xFF],
            [0x00, 0x00, 0x00],
            0.5,
            &[0.0; 8],
            "una frase bastante larga que no cabe entera",
        );
        assert!(buf.chunks_exact(4).any(|px| px == [255, 255, 255, 255]));
    }
}
