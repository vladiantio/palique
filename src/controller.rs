//! Service controller: dictation state machine, tray, IPC, and
//! transcription delivery.

use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread;
use std::time::Duration;

use ksni::blocking::Handle;

use crate::audio::{self, Beep, Recorder};
use crate::config::{self, Config, Target};
use crate::engine::{self, EngineRequest};
use crate::hud::{self, Hud};
use crate::ipc::{self, IpcCmd};
use crate::tray::{self, PaliqueTray, TrayState};
use crate::{clipboard, download, inject, notify};

pub enum Event {
    Command {
        cmd: IpcCmd,
        reply: Option<SyncSender<String>>,
    },
    Quit,
    MaxDuration {
        id: u64,
    },
    ReadyTimeout {
        generation: u64,
    },
    Transcribed {
        id: u64,
        target: Target,
        result: Result<Option<String>, String>,
    },
}

enum Phase {
    Idle,
    Recording {
        id: u64,
        target: Target,
        rec: Recorder,
        hud: Option<Hud>,
    },
    Transcribing {
        id: u64,
    },
}

struct Service {
    cfg: Config,
    tx: Sender<Event>,
    tray: Option<Handle<PaliqueTray>>,
    tray_state: TrayState,
    recording_target: Option<Target>,
    phase: Phase,
    last: Option<String>,
    next_id: u64,
    ready_generation: u64,
    engine_tx: Sender<EngineRequest>,
    socket_path: PathBuf,
}

pub fn run_service() -> Result<(), String> {
    let cfg = Config::load()?;
    config::ensure_runtime_dir()
        .map_err(|e| format!("could not create {}: {e}", config::runtime_dir().display()))?;

    let sock = config::socket_path();
    if sock.exists() {
        if ipc::service_is_alive() {
            eprintln!("palique: a service is already running");
            return Ok(());
        }
        let _ = std::fs::remove_file(&sock);
    }
    let listener = UnixListener::bind(&sock)
        .map_err(|e| format!("could not open socket {}: {e}", sock.display()))?;

    let (tx, rx): (Sender<Event>, Receiver<Event>) = mpsc::channel();
    let tray = tray::spawn(tx.clone(), TrayState::Idle);
    ipc::spawn_server(listener, tx.clone());
    let (engine_tx, _engine_handle) = engine::spawn_engine(cfg.clone());

    let mut svc = Service {
        cfg,
        tx,
        tray,
        tray_state: TrayState::Idle,
        recording_target: None,
        phase: Phase::Idle,
        last: None,
        next_id: 1,
        ready_generation: 0,
        engine_tx,
        socket_path: sock,
    };
    svc.refresh_tray();
    eprintln!("palique: service started (socket {})", svc.socket_path.display());

    for event in rx {
        svc.handle_event(event);
    }
    Ok(())
}

impl Service {
    fn refresh_tray(&self) {
        if let Some(handle) = &self.tray {
            tray::update(handle, self.tray_state, self.recording_target, self.last.is_some());
        }
    }

    fn set_tray(&mut self, state: TrayState, recording_target: Option<Target>) {
        self.tray_state = state;
        self.recording_target = recording_target;
        self.refresh_tray();
    }

    fn handle_event(&mut self, event: Event) {
        match event {
            Event::Command { cmd, reply } => {
                if cmd == IpcCmd::Quit {
                    if let Some(reply) = reply {
                        let _ = reply.send("ok Exiting".to_string());
                    }
                    self.shutdown();
                }
                let response = self.handle_command(cmd);
                if let Some(reply) = reply {
                    let _ = reply.send(response);
                }
            }
            Event::Quit => self.shutdown(),
            Event::MaxDuration { id } => {
                if let Phase::Recording { id: cur, .. } = &self.phase
                    && *cur == id
                {
                    eprintln!("palique: max duration reached; stopping recording");
                    self.stop_recording();
                }
            }
            Event::ReadyTimeout { generation } => {
                if generation == self.ready_generation
                    && self.tray_state == TrayState::Ready
                    && matches!(self.phase, Phase::Idle)
                {
                    self.set_tray(TrayState::Idle, None);
                }
            }
            Event::Transcribed { id, target, result } => {
                self.finish_transcription(id, target, result);
            }
        }
    }

    fn handle_command(&mut self, cmd: IpcCmd) -> String {
        match cmd {
            IpcCmd::Ping => "ok pong".to_string(),
            IpcCmd::Quit => "ok Exiting".to_string(),
            IpcCmd::Toggle(target) => self.toggle(target),
            IpcCmd::CopyLast => self.copy_last(),
            IpcCmd::TypeLast => self.type_last(),
        }
    }

    fn toggle(&mut self, requested: Option<Target>) -> String {
        match &self.phase {
            Phase::Idle => {
                let target = requested.unwrap_or(self.cfg.delivery.default_target);
                let id = self.next_id;
                self.next_id += 1;
                let (level_tx, level_rx) = if hud::enabled(&self.cfg.hud) {
                    let (tx, rx) = mpsc::channel();
                    (Some(tx), Some(rx))
                } else {
                    (None, None)
                };
                match Recorder::start(&self.cfg.audio.device, level_tx) {
                    Ok(rec) => {
                        let hud = level_rx.and_then(|rx| hud::spawn(self.cfg.hud.clone(), rx));
                        self.ready_generation += 1;
                        self.phase = Phase::Recording {
                            id,
                            target,
                            rec,
                            hud,
                        };
                        self.set_tray(TrayState::Recording, Some(target));
                        if self.cfg.audio.beep {
                            audio::play_beep(Beep::Start);
                        }
                        if self.cfg.audio.max_duration_secs > 0 {
                            let tx = self.tx.clone();
                            let secs = self.cfg.audio.max_duration_secs;
                            thread::spawn(move || {
                                thread::sleep(Duration::from_secs(secs));
                                let _ = tx.send(Event::MaxDuration { id });
                            });
                        }
                        "ok Recording…".to_string()
                    }
                    Err(e) => {
                        notify::error(&format!("Could not start recording: {e}"));
                        eprintln!("palique: could not start recording: {e}");
                        self.ready_generation += 1;
                        self.set_tray(TrayState::Error, None);
                        format!("err Could not start recording: {e}")
                    }
                }
            }
            Phase::Recording { .. } => {
                self.stop_recording();
                "ok Transcribing…".to_string()
            }
            Phase::Transcribing { .. } => {
                "ok Palique is already transcribing; wait for it to finish".to_string()
            }
        }
    }

    fn stop_recording(&mut self) {
        let prev = std::mem::replace(&mut self.phase, Phase::Idle);
        let Phase::Recording {
            id,
            target,
            rec,
            hud,
        } = prev
        else {
            self.phase = prev;
            return;
        };
        // The HUD hides before switching to Transcribing.
        drop(hud);
        let samples = rec.stop();
        if self.cfg.audio.beep {
            audio::play_beep(Beep::Stop);
        }
        self.phase = Phase::Transcribing { id };
        self.ready_generation += 1;
        self.set_tray(TrayState::Transcribing, None);

        if !audio::has_speech(&samples) {
            self.finish_transcription(id, target, Ok(None));
            return;
        }

        let cfg = self.cfg.clone();
        let tx = self.tx.clone();
        let engine_tx = self.engine_tx.clone();
        thread::spawn(move || {
            let result = (|| -> Result<Option<String>, String> {
                download::ensure_model(&cfg.model.name, true)?;
                let (reply_tx, reply_rx) = mpsc::channel();
                engine_tx
                    .send(EngineRequest::Transcribe {
                        samples,
                        reply: reply_tx,
                    })
                    .map_err(|_| "the transcription engine is not available".to_string())?;
                reply_rx
                    .recv()
                    .map_err(|_| "the transcription engine closed unexpectedly".to_string())?
            })();
            let _ = tx.send(Event::Transcribed { id, target, result });
        });
    }

    fn finish_transcription(
        &mut self,
        id: u64,
        target: Target,
        result: Result<Option<String>, String>,
    ) {
        match &self.phase {
            Phase::Transcribing { id: cur } if *cur == id => {}
            _ => return,
        }
        self.phase = Phase::Idle;
        match result {
            Ok(Some(mut text)) => {
                if self.cfg.trailing_space && !text.ends_with(' ') && !text.ends_with('\n') {
                    text.push(' ');
                }
                self.last = Some(text.clone());
                self.deliver(target, &text);
            }
            Ok(None) => {
                notify::error("No voice detected in the recording.");
                eprintln!("palique: no voice detected; not delivering text");
                self.set_tray(TrayState::Error, None);
            }
            Err(e) => {
                notify::error(&format!("Failed to transcribe: {e}"));
                eprintln!("palique: transcription failed: {e}");
                self.set_tray(TrayState::Error, None);
            }
        }
    }

    fn deliver(&mut self, target: Target, text: &str) {
        match target {
            Target::Cursor => match inject::type_text(text) {
                Ok(()) => self.mark_ready(),
                Err(e) => {
                    // Agreed fallback: if cursor insertion fails, copy to the clipboard.
                    let msg = match clipboard::copy(text) {
                        Ok(()) => format!(
                            "Could not insert at the cursor ({e}); the transcription was copied to the clipboard."
                        ),
                        Err(ce) => format!(
                            "Could not insert at the cursor ({e}) or copy to the clipboard ({ce})."
                        ),
                    };
                    notify::error(&msg);
                    eprintln!("palique: {msg}");
                    self.set_tray(TrayState::Error, None);
                }
            },
            Target::Clipboard => match clipboard::copy(text) {
                Ok(()) => self.mark_ready(),
                Err(e) => {
                    let msg = format!("Could not copy the transcription to the clipboard: {e}");
                    notify::error(&msg);
                    eprintln!("palique: {msg}");
                    self.set_tray(TrayState::Error, None);
                }
            },
        }
    }

    fn mark_ready(&mut self) {
        self.ready_generation += 1;
        let generation = self.ready_generation;
        self.set_tray(TrayState::Ready, None);
        let tx = self.tx.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(1500));
            let _ = tx.send(Event::ReadyTimeout { generation });
        });
    }

    fn copy_last(&mut self) -> String {
        let Some(text) = self.last.clone() else {
            return "err No transcription yet".to_string();
        };
        match clipboard::copy(&text) {
            Ok(()) => "ok Transcription copied to the clipboard".to_string(),
            Err(e) => {
                let msg = format!("Could not copy the transcription: {e}");
                notify::error(&msg);
                eprintln!("palique: {msg}");
                format!("err {msg}")
            }
        }
    }

    fn type_last(&mut self) -> String {
        let Some(text) = self.last.clone() else {
            return "err No transcription yet".to_string();
        };
        match inject::type_text(&text) {
            Ok(()) => "ok Transcription inserted at the cursor".to_string(),
            Err(e) => {
                let msg = match clipboard::copy(&text) {
                    Ok(()) => format!(
                        "Could not insert at the cursor ({e}); the transcription was copied to the clipboard."
                    ),
                    Err(ce) => format!(
                        "Could not insert at the cursor ({e}) or copy to the clipboard ({ce})."
                    ),
                };
                notify::error(&msg);
                eprintln!("palique: {msg}");
                format!("err {msg}")
            }
        }
    }

    fn shutdown(&mut self) -> ! {
        if let Phase::Recording { rec, hud, .. } = std::mem::replace(&mut self.phase, Phase::Idle) {
            drop(hud);
            drop(rec);
        }
        if let Some(handle) = &self.tray {
            handle.shutdown();
        }
        let _ = std::fs::remove_file(&self.socket_path);
        std::process::exit(0);
    }
}
