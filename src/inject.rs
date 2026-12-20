//! Cursor insertion (Wayland) via `zwp_virtual_keyboard_v1`.
//!
//! Minimal equivalent of `wtype` embedded in the binary: it does not need
//! `wtype`, `ydotool`, or root permissions. It builds an ephemeral XKB keymap
//! where each distinct character is assigned to a printable keycode and types it.

mod vk {
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/virtual-keyboard-unstable-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/virtual-keyboard-unstable-v1.xml");
}

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use wayland_client::Connection;
use wayland_client::Dispatch;
use wayland_client::EventQueue;
use wayland_client::Proxy;
use wayland_client::QueueHandle;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;

use crate::config;
use vk::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use vk::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;

/// evdev keycodes for the printable section of a PC keyboard (the same ones wtype uses).
/// Escape, Backspace, Tab, Enter, and modifiers are avoided.
const TEXT_KEYCODES: [u32; 48] = [
    2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 30, 31,
    32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 57,
];

/// Maximum XKB keymap code: last printable evdev (57) + 8.
const KEYMAP_MAXIMUM: u32 = 57 + 8;

const WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1: u32 = 1;
const WL_KEYBOARD_KEY_STATE_RELEASED: u32 = 0;
const WL_KEYBOARD_KEY_STATE_PRESSED: u32 = 1;

struct State;

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _state: &mut Self,
        _proxy: &WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &WlSeat,
        _event: <WlSeat as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpVirtualKeyboardManagerV1, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ZwpVirtualKeyboardManagerV1,
        _event: <ZwpVirtualKeyboardManagerV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpVirtualKeyboardV1, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ZwpVirtualKeyboardV1,
        _event: <ZwpVirtualKeyboardV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

/// XKB keysym name for a character (same criterion as wtype).
fn keysym_name(ch: char) -> Option<String> {
    match ch {
        '\n' => Some("Return".to_string()),
        '\t' => Some("Tab".to_string()),
        '\u{1b}' => Some("Escape".to_string()),
        c if (c as u32) < 0x20 || c == '\u{7f}' => None,
        c => Some(format!("U{:04X}", c as u32)),
    }
}

fn build_keymap(keysyms: &[String]) -> Vec<u8> {
    let mut km = String::new();
    km.push_str("xkb_keymap {\n");
    km.push_str("xkb_keycodes \"(unnamed)\" {\n");
    km.push_str("minimum = 8;\n");
    km.push_str(&format!("maximum = {KEYMAP_MAXIMUM};\n"));
    for (i, _) in keysyms.iter().enumerate() {
        km.push_str(&format!("<K{}> = {};\n", i + 1, TEXT_KEYCODES[i] + 8));
    }
    km.push_str("};\n");
    km.push_str("xkb_types \"(unnamed)\" { include \"complete\" };\n");
    km.push_str("xkb_compatibility \"(unnamed)\" { include \"complete\" };\n");
    km.push_str("xkb_symbols \"(unnamed)\" {\n");
    for (i, sym) in keysyms.iter().enumerate() {
        km.push_str(&format!("key <K{}> {{[{}]}};\n", i + 1, sym));
    }
    km.push_str("};\n");
    km.push_str("};\n");
    let mut bytes = km.into_bytes();
    bytes.push(0);
    bytes
}

fn upload_keymap(
    queue: &mut EventQueue<State>,
    state: &mut State,
    keyboard: &ZwpVirtualKeyboardV1,
    bytes: &[u8],
) -> Result<(), String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = config::ensure_runtime_dir()
        .map_err(|e| format!("could not create the runtime directory: {e}"))?;
    let path = dir.join(format!(
        "keymap-{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    // Read + write: the compositor mmaps the descriptor with PROT_READ.
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("could not create the temporary keymap: {e}"))?;
    file.write_all(bytes)
        .map_err(|e| format!("could not write the keymap: {e}"))?;
    file.flush()
        .map_err(|e| format!("could not flush the keymap: {e}"))?;
    // The file becomes anonymous (open but nameless) while the descriptor lives.
    let _ = fs::remove_file(&path);
    let size = bytes.len() as u32;
    keyboard.keymap(WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, file.as_fd(), size);
    queue
        .roundtrip(state)
        .map_err(|e| format!("Wayland error while uploading the keyboard map: {e}"))?;
    Ok(())
}

/// Inserts `text` into the focused window as if typed.
pub fn type_text(text: &str) -> Result<(), String> {
    let chars: Vec<char> = text.chars().filter(|c| keysym_name(*c).is_some()).collect();
    if chars.is_empty() {
        return Ok(());
    }

    let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland connection: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)
        .map_err(|e| format!("could not initialize Wayland: {e}"))?;
    let qh = queue.handle();

    let seat: WlSeat = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "the compositor does not expose wl_seat".to_string())?;
    let manager: ZwpVirtualKeyboardManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| {
            "the compositor does not support the virtual keyboard protocol (zwp_virtual_keyboard_manager_v1)"
                .to_string()
        })?;

    let keyboard = manager.create_virtual_keyboard(&seat, &qh, ());
    let mut state = State;
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("Wayland error: {e}"))?;

    let mut idx = 0usize;
    while idx < chars.len() {
        // Batch with at most as many distinct characters as printable keycodes available.
        let mut keysyms: Vec<String> = Vec::new();
        let mut batch: Vec<usize> = Vec::new();
        while idx < chars.len() {
            let name = keysym_name(chars[idx]).expect("character filtered");
            match keysyms.iter().position(|k| *k == name) {
                Some(pos) => {
                    batch.push(pos);
                    idx += 1;
                }
                None => {
                    if keysyms.len() >= TEXT_KEYCODES.len() {
                        break;
                    }
                    keysyms.push(name);
                    batch.push(keysyms.len() - 1);
                    idx += 1;
                }
            }
        }

        let keymap = build_keymap(&keysyms);
        upload_keymap(&mut queue, &mut state, &keyboard, &keymap)?;

        for logical in batch {
            let code = TEXT_KEYCODES[logical];
            keyboard.key(0, code, WL_KEYBOARD_KEY_STATE_PRESSED);
            queue
                .roundtrip(&mut state)
                .map_err(|e| format!("Wayland error while pressing a key: {e}"))?;
            thread::sleep(Duration::from_millis(2));
            keyboard.key(0, code, WL_KEYBOARD_KEY_STATE_RELEASED);
            queue
                .roundtrip(&mut state)
                .map_err(|e| format!("Wayland error while releasing a key: {e}"))?;
            thread::sleep(Duration::from_millis(2));
        }
    }

    keyboard.destroy();
    let _ = queue.roundtrip(&mut state);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keysym_names() {
        assert_eq!(keysym_name('G').as_deref(), Some("U0047"));
        assert_eq!(keysym_name('λ').as_deref(), Some("U03BB"));
        assert_eq!(keysym_name('\n').as_deref(), Some("Return"));
        assert_eq!(keysym_name('\t').as_deref(), Some("Tab"));
        assert_eq!(keysym_name('\u{7}'), None);
    }

    #[test]
    fn keymap_is_wtype_compatible() {
        let keysyms = vec!["U0047".to_string(), "U0072".to_string()];
        let km = build_keymap(&keysyms);
        assert_eq!(*km.last().unwrap(), 0);
        let text = std::str::from_utf8(&km[..km.len() - 1]).unwrap();
        assert!(text.contains("maximum = 65;"));
        assert!(text.contains("<K1> = 10;"));
        assert!(text.contains("<K2> = 11;"));
        assert!(text.contains("key <K1> {[U0047]};"));
        assert!(text.contains("key <K2> {[U0072]};"));
        assert_eq!(TEXT_KEYCODES.len(), 48);
    }
}
