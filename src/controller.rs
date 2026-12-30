//! Service controller: dictation state machine, tray, IPC, and
//! transcription delivery.

use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread;
use std::time::Duration;

use ksni::blocking::Handle;

use crate::audio::{self, Beep, Recorder};
use crate::config::{self, Config, EngineBackend, Target};
use crate::engine::{self, EngineRequest};
use crate::hud::{self, Hud};
use crate::ipc::{self, IpcCmd};
use crate::streaming::{self, StreamingRequest};
use crate::tinyasr::{self, TinyAsrRequest};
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
    TransientTimeout {
        generation: u64,
    },
    Transcribed {
        id: u64,
        target: Target,
        result: Result<Option<String>, String>,
    },
    StreamingPreview {
        id: u64,
        pending: String,
    },
    StreamingCommit {
        id: u64,
        text: String,
    },
    StreamingFinished {
        id: u64,
        result: Result<Option<String>, String>,
    },
    EngineSelected(EngineBackend),
}

enum Phase {
    Idle,
    Recording {
        id: u64,
        target: Target,
        rec: Recorder,
        hud: Option<Hud>,
    },
    Streaming {
        id: u64,
        rec: Recorder,
        hud: Option<Hud>,
        preview_tx: Option<Sender<String>>,
    },
    Transcribing {
        id: u64,
    },
}

struct StreamingSession {
    id: u64,
    target: Target,
    text: String,
    /// Reason cursor insertion failed mid-stream; when set, no more text is typed.
    fallback: Option<String>,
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
    tray_generation: u64,
    engine_tx: Sender<EngineRequest>,
    tinyasr_tx: Sender<TinyAsrRequest>,
    streaming_tx: Sender<StreamingRequest>,
    streaming: Option<StreamingSession>,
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
    let tray = tray::spawn(tx.clone(), TrayState::Idle, cfg.engine.backend);
    ipc::spawn_server(listener, tx.clone());
    let (engine_tx, _engine_handle) = engine::spawn_engine(cfg.clone());
    let (tinyasr_tx, _tinyasr_handle) = tinyasr::spawn_engine(cfg.clone(), tx.clone());
    let (streaming_tx, _streaming_handle) = streaming::spawn_engine(cfg.clone(), tx.clone());

    let mut svc = Service {
        cfg,
        tx,
        tray,
        tray_state: TrayState::Idle,
        recording_target: None,
        phase: Phase::Idle,
        last: None,
        next_id: 1,
        tray_generation: 0,
        engine_tx,
        tinyasr_tx,
        streaming_tx,
        streaming: None,
        socket_path: sock,
    };
    svc.refresh_tray();
    eprintln!(
        "palique: service started (socket {})",
        svc.socket_path.display()
    );

    for event in rx {
        svc.handle_event(event);
    }
    Ok(())
}

impl Service {
    fn refresh_tray(&self) {
        if let Some(handle) = &self.tray {
            tray::update(
                handle,
                self.tray_state,
                self.recording_target,
                self.last.is_some(),
                self.cfg.engine.backend,
            );
        }
    }

    fn set_tray(&mut self, state: TrayState, recording_target: Option<Target>) {
        self.tray_generation += 1;
        self.tray_state = state;
        self.recording_target = recording_target;
        self.refresh_tray();
    }

    /// Shows a state that returns to Idle on its own after a short delay.
    fn show_transient(&mut self, state: TrayState) {
        self.set_tray(state, None);
        let generation = self.tray_generation;
        let tx = self.tx.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(1500));
            let _ = tx.send(Event::TransientTimeout { generation });
        });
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
                if matches!(
                    &self.phase,
                    Phase::Recording { id: cur, .. } | Phase::Streaming { id: cur, .. } if *cur == id
                ) {
                    eprintln!("palique: max duration reached; stopping recording");
                    self.stop_recording();
                }
            }
            Event::TransientTimeout { generation } => {
                if generation == self.tray_generation
                    && matches!(self.tray_state, TrayState::Ready | TrayState::Error)
                    && matches!(self.phase, Phase::Idle)
                {
                    self.set_tray(TrayState::Idle, None);
                }
            }
            Event::Transcribed { id, target, result } => {
                self.finish_transcription(id, target, result);
            }
            Event::StreamingPreview { id, pending } => {
                self.handle_streaming_preview(id, pending);
            }
            Event::StreamingCommit { id, text } => {
                self.handle_streaming_commit(id, text);
            }
            Event::StreamingFinished { id, result } => {
                self.handle_streaming_finished(id, result);
            }
            Event::EngineSelected(backend) => self.select_engine(backend),
        }
    }

    fn select_engine(&mut self, backend: EngineBackend) {
        if !matches!(self.phase, Phase::Idle) {
            return;
        }
        let previous = self.cfg.engine.backend;
        if previous == backend {
            return;
        }
        self.cfg.engine.backend = backend;
        // Batch and streaming TinyASR share one engine thread and model.
        if !(previous.is_tinyasr() && backend.is_tinyasr()) {
            match previous {
                EngineBackend::Whisper => {
                    let _ = self.engine_tx.send(EngineRequest::Unload);
                }
                EngineBackend::Nemotron => {
                    let _ = self.streaming_tx.send(StreamingRequest::Unload);
                }
                EngineBackend::Tinyasr | EngineBackend::TinyasrStream => {
                    let _ = self.tinyasr_tx.send(TinyAsrRequest::Unload);
                }
            }
        }
        self.refresh_tray();
        if let Err(e) = config::save_engine_backend(backend) {
            let msg = format!("Could not save the transcription engine: {e}");
            notify::error(&msg);
            eprintln!("palique: {msg}");
        }
        notify::send(
            "Palique",
            &format!("Transcription engine: {}", backend.label()),
        );
        eprintln!(
            "palique: transcription engine switched to {}",
            backend.label()
        );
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
                match self.cfg.engine.backend {
                    EngineBackend::Whisper | EngineBackend::Tinyasr => {
                        self.start_batch_recording(target)
                    }
                    EngineBackend::Nemotron | EngineBackend::TinyasrStream => {
                        self.start_streaming_recording(target)
                    }
                }
            }
            Phase::Recording { .. } | Phase::Streaming { .. } => {
                self.stop_recording();
                "ok Transcribing…".to_string()
            }
            Phase::Transcribing { .. } => {
                "ok Palique is already transcribing; wait for it to finish".to_string()
            }
        }
    }

    fn schedule_max_duration(&self, id: u64) {
        if self.cfg.audio.max_duration_secs > 0 {
            let tx = self.tx.clone();
            let secs = self.cfg.audio.max_duration_secs;
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(secs));
                let _ = tx.send(Event::MaxDuration { id });
            });
        }
    }

    fn start_batch_recording(&mut self, target: Target) -> String {
        let id = self.next_id;
        self.next_id += 1;
        let (level_tx, level_rx) = if hud::enabled(&self.cfg.hud) {
            let (tx, rx) = mpsc::channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        match Recorder::start(&self.cfg.audio.device, level_tx, None) {
            Ok(rec) => {
                let hud = level_rx.and_then(|rx| hud::spawn(self.cfg.hud.clone(), rx, None));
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
                self.schedule_max_duration(id);
                "ok Recording…".to_string()
            }
            Err(e) => {
                notify::error(&format!("Could not start recording: {e}"));
                eprintln!("palique: could not start recording: {e}");
                self.show_transient(TrayState::Error);
                format!("err Could not start recording: {e}")
            }
        }
    }

    fn start_streaming_recording(&mut self, target: Target) -> String {
        let id = self.next_id;
        self.next_id += 1;
        let hud_on = hud::enabled(&self.cfg.hud);
        let (level_tx, preview_tx, hud_inputs) = if hud_on {
            let (ltx, lrx) = mpsc::channel();
            let (ptx, prx) = mpsc::channel();
            (Some(ltx), Some(ptx), Some((lrx, prx)))
        } else {
            (None, None, None)
        };

        let backend = self.cfg.engine.backend;
        let start_result = match backend {
            EngineBackend::TinyasrStream => self
                .tinyasr_tx
                .send(TinyAsrRequest::Start { id })
                .map_err(|e| e.to_string()),
            _ => self
                .streaming_tx
                .send(StreamingRequest::Start {
                    id,
                    language: self.cfg.nemotron_language_opt(),
                })
                .map_err(|e| e.to_string()),
        };
        if let Err(e) = start_result {
            let msg = format!("the streaming engine is not available: {e}");
            notify::error(&format!("Could not start streaming: {msg}"));
            eprintln!("palique: {msg}");
            self.show_transient(TrayState::Error);
            return format!("err Could not start streaming: {msg}");
        }

        let chunk_sink: audio::ChunkSink = match backend {
            EngineBackend::TinyasrStream => {
                let engine_tx = self.tinyasr_tx.clone();
                Box::new(move |samples| {
                    let _ = engine_tx.send(TinyAsrRequest::Chunk { id, samples });
                })
            }
            _ => {
                let engine_tx = self.streaming_tx.clone();
                Box::new(move |samples| {
                    let _ = engine_tx.send(StreamingRequest::Chunk { id, samples });
                })
            }
        };
        match Recorder::start(&self.cfg.audio.device, level_tx, Some(chunk_sink)) {
            Ok(rec) => {
                let hud = hud_inputs
                    .and_then(|(lrx, prx)| hud::spawn(self.cfg.hud.clone(), lrx, Some(prx)));
                self.streaming = Some(StreamingSession {
                    id,
                    target,
                    text: String::new(),
                    fallback: None,
                });
                self.phase = Phase::Streaming {
                    id,
                    rec,
                    hud,
                    preview_tx,
                };
                self.set_tray(TrayState::Streaming, Some(target));
                if self.cfg.audio.beep {
                    audio::play_beep(Beep::Start);
                }
                self.schedule_max_duration(id);
                "ok Streaming…".to_string()
            }
            Err(e) => {
                match backend {
                    EngineBackend::TinyasrStream => {
                        let _ = self.tinyasr_tx.send(TinyAsrRequest::Finish { id });
                    }
                    _ => {
                        let _ = self.streaming_tx.send(StreamingRequest::Finish { id });
                    }
                }
                notify::error(&format!("Could not start recording: {e}"));
                eprintln!("palique: could not start recording: {e}");
                self.show_transient(TrayState::Error);
                format!("err Could not start recording: {e}")
            }
        }
    }

    fn stop_recording(&mut self) {
        match &self.phase {
            Phase::Recording { .. } => self.stop_batch_recording(),
            Phase::Streaming { .. } => self.finish_streaming_capture(),
            _ => {}
        }
    }

    fn stop_batch_recording(&mut self) {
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
        self.set_tray(TrayState::Transcribing, None);

        if !audio::has_speech(&samples) {
            self.finish_transcription(id, target, Ok(None));
            return;
        }

        let cfg = self.cfg.clone();
        let tx = self.tx.clone();
        let engine_tx = self.engine_tx.clone();
        let tinyasr_tx = self.tinyasr_tx.clone();
        let backend = self.cfg.engine.backend;
        thread::spawn(move || {
            let result = (|| -> Result<Option<String>, String> {
                let (reply_tx, reply_rx) = mpsc::channel();
                match backend {
                    EngineBackend::Tinyasr => {
                        let pack = cfg.tinyasr_pack()?;
                        download::ensure_tinyasr_models(pack, true)?;
                        tinyasr_tx
                            .send(TinyAsrRequest::Transcribe {
                                samples,
                                reply: reply_tx,
                            })
                            .map_err(|_| "the transcription engine is not available".to_string())?;
                    }
                    _ => {
                        download::ensure_model(&cfg.whisper.model, true)?;
                        engine_tx
                            .send(EngineRequest::Transcribe {
                                samples,
                                reply: reply_tx,
                            })
                            .map_err(|_| "the transcription engine is not available".to_string())?;
                    }
                }
                reply_rx
                    .recv()
                    .map_err(|_| "the transcription engine closed unexpectedly".to_string())?
            })();
            let _ = tx.send(Event::Transcribed { id, target, result });
        });
    }

    /// Stops capture (if still active), drops the HUD and tells the streaming
    /// engine to flush the remaining audio.
    fn finish_streaming_capture(&mut self) {
        let prev = std::mem::replace(&mut self.phase, Phase::Idle);
        let Phase::Streaming { id, rec, hud, .. } = prev else {
            self.phase = prev;
            return;
        };
        // The HUD hides before switching to Transcribing.
        drop(hud);
        let _ = rec.stop();
        if self.cfg.audio.beep {
            audio::play_beep(Beep::Stop);
        }
        self.phase = Phase::Transcribing { id };
        self.set_tray(TrayState::Transcribing, None);
        let sent = match self.cfg.engine.backend {
            EngineBackend::TinyasrStream => {
                self.tinyasr_tx.send(TinyAsrRequest::Finish { id }).is_ok()
            }
            _ => self
                .streaming_tx
                .send(StreamingRequest::Finish { id })
                .is_ok(),
        };
        if !sent {
            self.handle_streaming_finished(id, Err("the streaming engine is not available".into()));
        }
    }

    fn handle_streaming_preview(&mut self, id: u64, pending: String) {
        if !self.streaming.as_ref().is_some_and(|s| s.id == id) {
            return;
        }
        if let Phase::Streaming {
            id: cur,
            preview_tx,
            ..
        } = &self.phase
            && *cur == id
            && let Some(tx) = preview_tx
        {
            let _ = tx.send(pending);
        }
    }

    fn handle_streaming_commit(&mut self, id: u64, text: String) {
        let failure = {
            let Some(session) = self.streaming.as_mut() else {
                return;
            };
            if session.id != id {
                return;
            }
            session.text.push_str(&text);
            if session.target != Target::Cursor || session.fallback.is_some() {
                return;
            }
            match inject::type_text(&text) {
                Ok(()) => return,
                Err(e) => {
                    session.fallback = Some(e.clone());
                    e
                }
            }
        };
        // Cursor insertion failed mid-stream: stop capturing, finish the stream,
        // and let StreamingFinished copy the full transcription to the clipboard.
        eprintln!("palique: cursor insertion failed while streaming: {failure}");
        if matches!(&self.phase, Phase::Streaming { id: cur, .. } if *cur == id) {
            self.finish_streaming_capture();
        }
    }

    fn handle_streaming_finished(&mut self, id: u64, result: Result<Option<String>, String>) {
        if !self.streaming.as_ref().is_some_and(|s| s.id == id) {
            return;
        }
        if matches!(&self.phase, Phase::Streaming { id: cur, .. } if *cur == id) {
            // The engine ended before the user stopped (e.g. model load error).
            let prev = std::mem::replace(&mut self.phase, Phase::Idle);
            if let Phase::Streaming { rec, hud, .. } = prev {
                drop(hud);
                let _ = rec.stop();
            }
            if self.cfg.audio.beep {
                audio::play_beep(Beep::Stop);
            }
        } else if matches!(&self.phase, Phase::Transcribing { id: cur } if *cur == id) {
            self.phase = Phase::Idle;
        } else {
            return;
        }

        let session = self.streaming.take().expect("streaming session checked");
        let had_committed_text = !session.text.is_empty();
        let mut text = if had_committed_text {
            Some(session.text)
        } else {
            match &result {
                Ok(Some(t)) if !t.is_empty() => Some(t.clone()),
                _ => None,
            }
        };

        if let Some(reason) = session.fallback {
            match text.take() {
                Some(mut t) => {
                    self.append_trailing_space(&mut t);
                    self.last = Some(t.clone());
                    let msg = match clipboard::copy(&t) {
                        Ok(()) => format!(
                            "Could not insert at the cursor ({reason}); the transcription was copied to the clipboard."
                        ),
                        Err(ce) => format!(
                            "Could not insert at the cursor ({reason}) or copy to the clipboard ({ce})."
                        ),
                    };
                    notify::error(&msg);
                    eprintln!("palique: {msg}");
                    self.show_transient(TrayState::Error);
                }
                None => {
                    let msg = format!("Could not insert at the cursor: {reason}");
                    notify::error(&msg);
                    eprintln!("palique: {msg}");
                    self.show_transient(TrayState::Error);
                }
            }
            return;
        }

        match result {
            Err(e) => {
                let msg = match text.take() {
                    Some(mut t) => {
                        self.append_trailing_space(&mut t);
                        self.last = Some(t.clone());
                        match clipboard::copy(&t) {
                            Ok(()) => format!(
                                "Failed to transcribe: {e}; the partial transcription was copied to the clipboard."
                            ),
                            Err(ce) => format!(
                                "Failed to transcribe: {e}; could not copy the partial transcription to the clipboard ({ce})."
                            ),
                        }
                    }
                    None => format!("Failed to transcribe: {e}"),
                };
                notify::error(&msg);
                eprintln!("palique: {msg}");
                self.show_transient(TrayState::Error);
            }
            Ok(_) => match text.take() {
                Some(mut t) => {
                    let appended_space = self.append_trailing_space(&mut t);
                    self.last = Some(t.clone());
                    match session.target {
                        Target::Cursor => {
                            // Text committed during streaming was already typed;
                            // only the optional trailing space (or an uncommitted
                            // fallback text) still needs inserting.
                            let to_type = if had_committed_text {
                                if appended_space { Some(" ") } else { None }
                            } else {
                                Some(t.as_str())
                            };
                            if let Some(part) = to_type
                                && let Err(e) = inject::type_text(part)
                            {
                                let msg = match clipboard::copy(&t) {
                                    Ok(()) => format!(
                                        "Could not insert at the cursor ({e}); the transcription was copied to the clipboard."
                                    ),
                                    Err(ce) => format!(
                                        "Could not insert at the cursor ({e}) or copy to the clipboard ({ce})."
                                    ),
                                };
                                notify::error(&msg);
                                eprintln!("palique: {msg}");
                                self.show_transient(TrayState::Error);
                                return;
                            }
                            self.mark_ready();
                        }
                        Target::Clipboard => match clipboard::copy(&t) {
                            Ok(()) => self.mark_ready(),
                            Err(e) => {
                                let msg = format!(
                                    "Could not copy the transcription to the clipboard: {e}"
                                );
                                notify::error(&msg);
                                eprintln!("palique: {msg}");
                                self.show_transient(TrayState::Error);
                            }
                        },
                    }
                }
                None => {
                    notify::error("No voice detected in the recording.");
                    eprintln!("palique: no voice detected; not delivering text");
                    self.show_transient(TrayState::Error);
                }
            },
        }
    }

    fn append_trailing_space(&self, text: &mut String) -> bool {
        if self.cfg.trailing_space && !text.ends_with(' ') && !text.ends_with('\n') {
            text.push(' ');
            true
        } else {
            false
        }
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
                self.show_transient(TrayState::Error);
            }
            Err(e) => {
                notify::error(&format!("Failed to transcribe: {e}"));
                eprintln!("palique: transcription failed: {e}");
                self.show_transient(TrayState::Error);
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
                    self.show_transient(TrayState::Error);
                }
            },
            Target::Clipboard => match clipboard::copy(text) {
                Ok(()) => self.mark_ready(),
                Err(e) => {
                    let msg = format!("Could not copy the transcription to the clipboard: {e}");
                    notify::error(&msg);
                    eprintln!("palique: {msg}");
                    self.show_transient(TrayState::Error);
                }
            },
        }
    }

    fn mark_ready(&mut self) {
        self.show_transient(TrayState::Ready);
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
        match std::mem::replace(&mut self.phase, Phase::Idle) {
            Phase::Recording { rec, hud, .. } => {
                drop(hud);
                drop(rec);
            }
            Phase::Streaming { rec, hud, .. } => {
                drop(hud);
                drop(rec);
            }
            _ => {}
        }
        if let Some(handle) = &self.tray {
            handle.shutdown();
        }
        let _ = std::fs::remove_file(&self.socket_path);
        std::process::exit(0);
    }
}
