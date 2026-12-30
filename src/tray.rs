//! StatusNotifierItem tray icon (no GTK: pure D-Bus with `ksni`).

use std::sync::LazyLock;
use std::sync::mpsc::Sender;

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{Icon, ToolTip, Tray};

use crate::config::{EngineBackend, Target};
use crate::controller::Event;
use crate::ipc::IpcCmd;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayState {
    Idle,
    Recording,
    Streaming,
    Transcribing,
    Ready,
    Error,
}

impl TrayState {
    pub fn label(self) -> &'static str {
        match self {
            TrayState::Idle => "Idle",
            TrayState::Recording => "Recording…",
            TrayState::Streaming => "Streaming…",
            TrayState::Transcribing => "Transcribing…",
            TrayState::Ready => "Ready",
            TrayState::Error => "Error",
        }
    }
}

const ICON_SIZES: [i32; 2] = [22, 44];

fn to_icon(rgba: &[u8], size: i32) -> Icon {
    let mut data = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        // RGBA -> ARGB32 in network order (A, R, G, B)
        data.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
    }
    Icon {
        width: size,
        height: size,
        data,
    }
}

macro_rules! icons_for_state {
    ($name:ident, $state22:literal, $state44:literal) => {
        static $name: LazyLock<Vec<Icon>> = LazyLock::new(|| {
            vec![
                to_icon(
                    include_bytes!(concat!("../assets/icons/", $state22, "_22.rgba")),
                    ICON_SIZES[0],
                ),
                to_icon(
                    include_bytes!(concat!("../assets/icons/", $state44, "_44.rgba")),
                    ICON_SIZES[1],
                ),
            ]
        });
    };
}

icons_for_state!(ICONS_IDLE, "idle", "idle");
icons_for_state!(ICONS_RECORDING, "recording", "recording");
icons_for_state!(ICONS_TRANSCRIBING, "transcribing", "transcribing");
icons_for_state!(ICONS_READY, "ready", "ready");
icons_for_state!(ICONS_ERROR, "error", "error");

pub fn icons_for(state: TrayState) -> Vec<Icon> {
    match state {
        TrayState::Idle => ICONS_IDLE.clone(),
        TrayState::Recording | TrayState::Streaming => ICONS_RECORDING.clone(),
        TrayState::Transcribing => ICONS_TRANSCRIBING.clone(),
        TrayState::Ready => ICONS_READY.clone(),
        TrayState::Error => ICONS_ERROR.clone(),
    }
}

pub struct PaliqueTray {
    pub state: TrayState,
    pub recording_target: Option<Target>,
    pub has_last: bool,
    pub engine: EngineBackend,
    tx: Sender<Event>,
}

impl PaliqueTray {
    fn send(&self, cmd: IpcCmd) {
        let _ = self.tx.send(Event::Command { cmd, reply: None });
    }

    fn item(
        label: &str,
        enabled: bool,
        activate: impl Fn(&mut Self) + Send + 'static,
    ) -> MenuItem<Self> {
        StandardItem {
            label: label.to_string(),
            enabled,
            activate: Box::new(activate),
            ..Default::default()
        }
        .into()
    }

    fn engine_menu(engine: EngineBackend, enabled: bool) -> MenuItem<Self> {
        let selected = match engine {
            EngineBackend::Whisper => 0,
            EngineBackend::Nemotron => 1,
            EngineBackend::Tinyasr => 2,
            EngineBackend::TinyasrStream => 3,
        };
        SubMenu {
            label: "Engine".into(),
            enabled,
            submenu: vec![RadioGroup {
                selected,
                select: Box::new(|tray: &mut Self, index: usize| {
                    let backend = match index {
                        0 => EngineBackend::Whisper,
                        1 => EngineBackend::Nemotron,
                        2 => EngineBackend::Tinyasr,
                        3 => EngineBackend::TinyasrStream,
                        _ => return,
                    };
                    let _ = tray.tx.send(Event::EngineSelected(backend));
                }),
                options: vec![
                    RadioItem {
                        label: EngineBackend::Whisper.label().into(),
                        enabled,
                        ..Default::default()
                    },
                    RadioItem {
                        label: EngineBackend::Nemotron.label().into(),
                        enabled,
                        ..Default::default()
                    },
                    RadioItem {
                        label: EngineBackend::Tinyasr.label().into(),
                        enabled,
                        ..Default::default()
                    },
                    RadioItem {
                        label: EngineBackend::TinyasrStream.label().into(),
                        enabled,
                        ..Default::default()
                    },
                ],
            }
            .into()],
            ..Default::default()
        }
        .into()
    }
}

impl Tray for PaliqueTray {
    fn id(&self) -> String {
        "palique".into()
    }

    fn title(&self) -> String {
        "Palique".into()
    }

    fn status(&self) -> ksni::Status {
        ksni::Status::Active
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        icons_for(self.state)
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "Palique".into(),
            description: format!("{} ({})", self.state.label(), self.engine.label()),
            ..Default::default()
        }
    }

    /// Left click: toggles a dictation with the default target.
    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(IpcCmd::Toggle(None));
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let busy = self.state == TrayState::Transcribing;
        let streaming = self.state == TrayState::Streaming;
        let stop_label = if streaming {
            "Stop streaming"
        } else {
            "Stop recording"
        };
        let recording_cursor = self.recording_target == Some(Target::Cursor);
        let recording_clipboard = self.recording_target == Some(Target::Clipboard);

        let (primary_label, primary_enabled) = if recording_cursor {
            (stop_label, true)
        } else if recording_clipboard || busy {
            ("Start dictation", false)
        } else {
            ("Start dictation", true)
        };

        let (clip_label, clip_enabled) = if recording_clipboard {
            (stop_label, true)
        } else if recording_cursor || busy {
            ("Start clipboard dictation", false)
        } else {
            ("Start clipboard dictation", true)
        };
        let engine_enabled = !matches!(
            self.state,
            TrayState::Recording | TrayState::Streaming | TrayState::Transcribing
        );

        vec![
            Self::item(primary_label, primary_enabled, |t| {
                t.send(IpcCmd::Toggle(None));
            }),
            Self::item(clip_label, clip_enabled, |t| {
                t.send(IpcCmd::Toggle(Some(Target::Clipboard)));
            }),
            Self::item("Copy last transcription", self.has_last, |t| {
                t.send(IpcCmd::CopyLast);
            }),
            Self::item("Insert last transcription at cursor", self.has_last, |t| {
                t.send(IpcCmd::TypeLast);
            }),
            MenuItem::Separator,
            Self::engine_menu(self.engine, engine_enabled),
            MenuItem::Separator,
            Self::item("Quit", true, |t| {
                let _ = t.tx.send(Event::Quit);
            }),
        ]
    }
}

/// Registers the tray icon. Returns `None` if no tray is available.
pub fn spawn(
    tx: Sender<Event>,
    initial_state: TrayState,
    engine: EngineBackend,
) -> Option<Handle<PaliqueTray>> {
    if std::env::var_os("PALIQUE_NO_TRAY").is_some() {
        return None;
    }
    let tray = PaliqueTray {
        state: initial_state,
        recording_target: None,
        has_last: false,
        engine,
        tx,
    };
    match tray.assume_sni_available(true).spawn() {
        Ok(handle) => Some(handle),
        Err(e) => {
            eprintln!("palique: warning: could not show the tray icon: {e}");
            None
        }
    }
}

/// Updates the visible fields of the tray icon.
pub fn update(
    handle: &Handle<PaliqueTray>,
    state: TrayState,
    recording_target: Option<Target>,
    has_last: bool,
    engine: EngineBackend,
) {
    handle.update(|tray| {
        tray.state = state;
        tray.recording_target = recording_target;
        tray.has_last = has_last;
        tray.engine = engine;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn tooltip_shows_state_and_engine() {
        let (tx, _rx) = mpsc::channel();
        let mut tray = PaliqueTray {
            state: TrayState::Idle,
            recording_target: None,
            has_last: false,
            engine: EngineBackend::Whisper,
            tx,
        };
        let tip = tray.tool_tip();
        assert_eq!(tip.title, "Palique");
        assert_eq!(tip.description, "Idle (Whisper)");

        tray.state = TrayState::Streaming;
        tray.engine = EngineBackend::Nemotron;
        assert_eq!(tray.tool_tip().description, "Streaming… (Nemotron)");
        tray.engine = EngineBackend::TinyasrStream;
        assert_eq!(
            tray.tool_tip().description,
            "Streaming… (TinyASR Streaming)"
        );
    }

    #[test]
    fn menu_stops_streaming_when_streaming() {
        let (tx, _rx) = mpsc::channel();
        let mut tray = PaliqueTray {
            state: TrayState::Streaming,
            recording_target: Some(Target::Cursor),
            has_last: false,
            engine: EngineBackend::Nemotron,
            tx,
        };
        let labels = |tray: &PaliqueTray| -> Vec<String> {
            tray.menu()
                .into_iter()
                .filter_map(|item| match item {
                    MenuItem::Standard(item) => Some(item.label),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(labels(&tray)[0], "Stop streaming");
        tray.recording_target = Some(Target::Clipboard);
        assert_eq!(labels(&tray)[1], "Stop streaming");

        tray.state = TrayState::Recording;
        tray.recording_target = Some(Target::Cursor);
        assert_eq!(labels(&tray)[0], "Stop recording");
    }

    #[test]
    fn engine_menu_marks_active_and_disables_while_busy() {
        let (tx, rx) = mpsc::channel();
        let mut tray = PaliqueTray {
            state: TrayState::Idle,
            recording_target: None,
            has_last: false,
            engine: EngineBackend::Whisper,
            tx,
        };
        fn engine_submenu(tray: &PaliqueTray) -> SubMenu<PaliqueTray> {
            tray.menu()
                .into_iter()
                .find_map(|item| match item {
                    MenuItem::SubMenu(sub) if sub.label == "Engine" => Some(sub),
                    _ => None,
                })
                .expect("engine submenu")
        }

        let sub = engine_submenu(&tray);
        assert!(sub.enabled);
        let MenuItem::RadioGroup(group) = &sub.submenu[0] else {
            panic!("expected radio group");
        };
        assert_eq!(group.selected, 0);
        assert_eq!(group.options[0].label, "Whisper");
        assert_eq!(group.options[1].label, "Nemotron");
        assert_eq!(group.options[2].label, "TinyASR");
        assert_eq!(group.options[3].label, "TinyASR Streaming");
        assert!(group.options.iter().all(|option| option.enabled));

        (group.select)(&mut tray, 1);
        match rx.try_recv().expect("engine event") {
            Event::EngineSelected(EngineBackend::Nemotron) => {}
            _ => panic!("unexpected event"),
        }
        (group.select)(&mut tray, 2);
        match rx.try_recv().expect("engine event") {
            Event::EngineSelected(EngineBackend::Tinyasr) => {}
            _ => panic!("unexpected event"),
        }
        (group.select)(&mut tray, 3);
        match rx.try_recv().expect("engine event") {
            Event::EngineSelected(EngineBackend::TinyasrStream) => {}
            _ => panic!("unexpected event"),
        }

        for state in [
            TrayState::Recording,
            TrayState::Streaming,
            TrayState::Transcribing,
        ] {
            tray.state = state;
            let sub = engine_submenu(&tray);
            assert!(!sub.enabled);
            let MenuItem::RadioGroup(group) = &sub.submenu[0] else {
                panic!("expected radio group");
            };
            assert!(group.options.iter().all(|option| !option.enabled));
        }
        for state in [TrayState::Idle, TrayState::Ready, TrayState::Error] {
            tray.state = state;
            assert!(engine_submenu(&tray).enabled);
        }
    }

    #[test]
    fn icons_have_expected_argb_sizes() {
        for state in [
            TrayState::Idle,
            TrayState::Recording,
            TrayState::Streaming,
            TrayState::Transcribing,
            TrayState::Ready,
            TrayState::Error,
        ] {
            let icons = icons_for(state);
            assert_eq!(icons.len(), 2);
            assert_eq!(icons[0].width, 22);
            assert_eq!(icons[0].data.len(), 22 * 22 * 4);
            assert_eq!(icons[1].width, 44);
            assert_eq!(icons[1].data.len(), 44 * 44 * 4);
        }
    }
}
