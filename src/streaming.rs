//! Streaming engine thread for Nemotron 3.5 over NeMo-Speech.cpp.
//!
//! Lazy model loading, cache-aware streaming, LocalAgreement-2 commits and
//! release after inactivity. Events go to the controller on the main channel.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use crate::agreement::Agreement;
use crate::config::{Config, ModelDevice};
use crate::controller::Event;
use crate::download;
use crate::nemo::{NemoRecognizer, NemoStream};

pub enum StreamingRequest {
    Start { id: u64, language: Option<String> },
    Chunk { id: u64, samples: Vec<f32> },
    Finish { id: u64 },
    /// Releases the loaded model immediately (used when switching engines).
    Unload,
}

struct Loaded {
    recognizer: NemoRecognizer,
}

struct ActiveSession {
    id: u64,
    stream: NemoStream,
    agreement: Agreement,
    last_pending: Option<String>,
}

/// Starts the streaming engine thread.
pub fn spawn_engine(
    cfg: Config,
    event_tx: Sender<Event>,
) -> (Sender<StreamingRequest>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || engine_loop(cfg, rx, event_tx));
    (tx, handle)
}

fn engine_loop(cfg: Config, rx: Receiver<StreamingRequest>, event_tx: Sender<Event>) {
    let idle = Duration::from_secs(cfg.model.idle_unload_secs);
    let mut model: Option<Loaded> = None;
    let mut active: Option<ActiveSession> = None;

    loop {
        let msg = if active.is_some() || idle.is_zero() {
            match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => break,
            }
        } else {
            match rx.recv_timeout(idle) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => {
                    if model.take().is_some() {
                        eprintln!(
                            "palique: streaming model released after {} s of inactivity",
                            cfg.model.idle_unload_secs
                        );
                    }
                    None
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        };

        let Some(request) = msg else { continue };
        match request {
            StreamingRequest::Start { id, language } => {
                // A leftover session should not happen; close it so its stream is freed.
                if let Some(old) = active.take() {
                    let _ = event_tx.send(Event::StreamingFinished {
                        id: old.id,
                        result: Err("streaming session restarted".into()),
                    });
                }
                if let Err(e) = ensure_model(&cfg, &mut model) {
                    let _ = event_tx.send(Event::StreamingFinished { id, result: Err(e) });
                    continue;
                }
                let loaded = model.as_ref().expect("model loaded");
                match loaded
                    .recognizer
                    .create_stream(language.as_deref(), cfg.streaming.endpoint_ms)
                {
                    Ok(stream) => {
                        active = Some(ActiveSession {
                            id,
                            stream,
                            agreement: Agreement::new(),
                            last_pending: None,
                        });
                    }
                    Err(e) => {
                        let _ = event_tx.send(Event::StreamingFinished { id, result: Err(e) });
                    }
                }
            }
            StreamingRequest::Chunk { id, samples } => {
                let Some(session) = active.as_mut() else {
                    continue;
                };
                if session.id != id {
                    continue;
                }
                let result = (|| -> Result<(), String> {
                    session.stream.push(&samples)?;
                    drain_results(session, &event_tx)
                })();
                if let Err(e) = result {
                    let failed = active.take().expect("active session");
                    let _ = event_tx.send(Event::StreamingFinished {
                        id: failed.id,
                        result: Err(e),
                    });
                }
            }
            StreamingRequest::Finish { id } => {
                let Some(mut session) = active.take() else {
                    continue;
                };
                if session.id != id {
                    active = Some(session);
                    continue;
                }
                let result = (|| -> Result<Option<String>, String> {
                    session.stream.finish()?;
                    drain_results(&mut session, &event_tx)?;
                    if session.agreement.is_empty() {
                        Ok(None)
                    } else {
                        Ok(Some(session.agreement.total_text().to_string()))
                    }
                })();
                let _ = event_tx.send(Event::StreamingFinished { id, result });
            }
            StreamingRequest::Unload => {
                if let Some(old) = active.take() {
                    let _ = event_tx.send(Event::StreamingFinished {
                        id: old.id,
                        result: Err("streaming session stopped by engine switch".into()),
                    });
                }
                if model.take().is_some() {
                    eprintln!("palique: streaming model released after engine switch");
                }
            }
        }
    }
}

fn ensure_model(cfg: &Config, slot: &mut Option<Loaded>) -> Result<(), String> {
    if slot.is_some() {
        return Ok(());
    }
    let path = download::ensure_streaming_model(&cfg.streaming.model, true)?;
    let attempt = |gpu: i32| -> Result<NemoRecognizer, String> {
        NemoRecognizer::load(
            &path,
            gpu,
            cfg.streaming.chunk_ms,
            cfg.streaming.endpoint_ms,
        )
    };
    let try_gpu = matches!(cfg.model.device, ModelDevice::Auto | ModelDevice::Cuda);
    let recognizer = if try_gpu {
        match attempt(0) {
            Ok(rec) => {
                eprintln!(
                    "palique: streaming model {} loaded (GPU, NeMo-Speech.cpp {})",
                    cfg.streaming.model,
                    rec.version()
                );
                rec
            }
            Err(first) => {
                if cfg.model.device == ModelDevice::Auto {
                    eprintln!(
                        "palique: failed to load the streaming model on GPU ({first}); retrying on CPU"
                    );
                    let rec = attempt(-1).map_err(|e| {
                        format!(
                            "could not load the streaming model: {first}; CPU retry failed: {e}"
                        )
                    })?;
                    eprintln!(
                        "palique: streaming model {} loaded (CPU, NeMo-Speech.cpp {})",
                        cfg.streaming.model,
                        rec.version()
                    );
                    rec
                } else {
                    return Err(format!("could not load the streaming model: {first}"));
                }
            }
        }
    } else {
        let rec = attempt(-1).map_err(|e| format!("could not load the streaming model: {e}"))?;
        eprintln!(
            "palique: streaming model {} loaded (CPU, NeMo-Speech.cpp {})",
            cfg.streaming.model,
            rec.version()
        );
        rec
    };
    *slot = Some(Loaded { recognizer });
    Ok(())
}

fn drain_results(session: &mut ActiveSession, event_tx: &Sender<Event>) -> Result<(), String> {
    while let Some((is_final, text)) = session.stream.next()? {
        let update = if is_final {
            session.agreement.final_result(&text)
        } else {
            session.agreement.interim(&text)
        };
        if let Some(commit) = update.commit {
            let _ = event_tx.send(Event::StreamingCommit {
                id: session.id,
                text: commit,
            });
        }
        if session.last_pending.as_deref() != Some(update.pending.as_str()) {
            session.last_pending = Some(update.pending.clone());
            let _ = event_tx.send(Event::StreamingPreview {
                id: session.id,
                pending: update.pending,
            });
        }
    }
    Ok(())
}
