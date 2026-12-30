//! TinyASR engine on its own thread: batch transcription (`Transcription`) and
//! streaming sessions (`Session`) share lazy model loading, language handling,
//! and release after inactivity. TinyASR runs on CPU only, so `engine.device` is
//! ignored.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use crate::config::{self, Config};
use crate::controller::Event;
use crate::download;

pub enum TinyAsrRequest {
    Transcribe {
        samples: Vec<f32>,
        reply: Sender<Result<Option<String>, String>>,
    },
    Start {
        id: u64,
    },
    Chunk {
        id: u64,
        samples: Vec<f32>,
    },
    Finish {
        id: u64,
    },
    /// Releases the loaded model immediately (used when switching engines).
    Unload,
}

/// Starts the TinyASR engine thread. The model is loaded on the first request
/// and released after `engine.idle_unload_secs` seconds without work.
pub fn spawn_engine(
    cfg: Config,
    event_tx: Sender<Event>,
) -> (Sender<TinyAsrRequest>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || engine_loop(cfg, rx, event_tx));
    (tx, handle)
}

fn engine_loop(cfg: Config, rx: Receiver<TinyAsrRequest>, event_tx: Sender<Event>) {
    let idle = Duration::from_secs(cfg.engine.idle_unload_secs);
    let mut models: Option<tinyasr::Models> = None;
    let mut queued: Option<TinyAsrRequest> = None;

    loop {
        let msg = if let Some(request) = queued.take() {
            Some(request)
        } else if idle.is_zero() {
            match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => break,
            }
        } else {
            match rx.recv_timeout(idle) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => {
                    if models.take().is_some() {
                        eprintln!(
                            "palique: tinyasr model released after {} s of inactivity",
                            cfg.engine.idle_unload_secs
                        );
                    }
                    None
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        };

        match msg {
            Some(TinyAsrRequest::Transcribe { samples, reply }) => {
                let result = transcribe(&mut models, &cfg, &samples);
                let _ = reply.send(result);
            }
            Some(TinyAsrRequest::Start { id }) => {
                queued = run_stream(&cfg, &rx, &event_tx, &mut models, id);
            }
            Some(TinyAsrRequest::Chunk { .. }) | Some(TinyAsrRequest::Finish { .. }) => {}
            Some(TinyAsrRequest::Unload) => {
                if models.take().is_some() {
                    eprintln!("palique: tinyasr model released after engine switch");
                }
            }
            None => {}
        }
    }
}

fn cpu_threads(cfg: &Config) -> usize {
    if cfg.tinyasr.threads > 0 {
        return cfg.tinyasr.threads;
    }
    thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .max(1)
}

fn ensure_models(cfg: &Config, slot: &mut Option<tinyasr::Models>) -> Result<(), String> {
    if slot.is_some() {
        return Ok(());
    }
    let pack = cfg.tinyasr_pack()?;
    let _ = download::ensure_tinyasr_models(pack, true)?;
    *slot = Some(load_models(cfg)?);
    Ok(())
}

fn load_models(cfg: &Config) -> Result<tinyasr::Models, String> {
    let pack = cfg.tinyasr_pack()?;
    let asr = config::tinyasr_model_path(pack);
    let vad = config::tinyasr_vad_path();
    if !asr.is_file() || !vad.is_file() {
        return Err(format!(
            "tinyasr model {pack} not found at {}; run `palique model download`",
            asr.display()
        ));
    }
    let mut models = tinyasr::Models::load_file(&asr, &vad)
        .map_err(|e| format!("could not load tinyasr model {pack}: {e}"))?;
    models.set_threads(cpu_threads(cfg));
    eprintln!(
        "palique: tinyasr model {pack} loaded (CPU, tinyasr {}; engine.device ignored)",
        tinyasr::version()
    );
    Ok(models)
}

fn transcribe(
    models_slot: &mut Option<tinyasr::Models>,
    cfg: &Config,
    samples: &[f32],
) -> Result<Option<String>, String> {
    if samples.is_empty() {
        return Ok(None);
    }
    let pack = cfg.tinyasr_pack()?;
    ensure_models(cfg, models_slot)?;
    let models = models_slot.as_ref().expect("model loaded");
    let langs = models.langs();
    let language = resolve_language(cfg.language.trim(), &langs);
    let mut tr = tinyasr::Transcription::new(models, &language, cfg.tinyasr.beam)
        .map_err(|e| format!("tinyasr ({pack}): {e}"))?;
    let hotwords = cfg.tinyasr_hotwords();
    if !hotwords.is_empty() {
        tr.set_context_phrases(&hotwords, 0.0);
    }
    tr.push(samples);
    tr.finish();
    let mut text = String::new();
    for piece in tr {
        append_words(&mut text, &piece);
    }
    let text = text.trim();
    if text.is_empty() {
        Ok(None)
    } else {
        Ok(Some(text.to_string()))
    }
}

fn create_session<'m>(
    models: &'m tinyasr::Models,
    cfg: &Config,
) -> Result<tinyasr::Session<'m>, String> {
    let pack = cfg.tinyasr_pack()?;
    let langs = models.langs();
    let language = resolve_language(cfg.language.trim(), &langs);
    let options = tinyasr::Options {
        beam: cfg.tinyasr.beam,
        low_cpu: cfg.tinyasr.low_cpu,
        ..Default::default()
    };
    let mut session = tinyasr::Session::new(models, &language, options)
        .map_err(|e| format!("tinyasr ({pack}): {e}"))?;
    let hotwords = cfg.tinyasr_hotwords();
    if !hotwords.is_empty() {
        session.set_context_phrases(&hotwords, 0.0);
    }
    Ok(session)
}

enum StreamEnd {
    Finished,
    Unload,
    Restart(TinyAsrRequest),
    Disconnected,
}

#[derive(Default)]
struct StreamOutput {
    total: String,
    last_pending: String,
}

/// Runs one streaming session until `Finish`, `Unload` or a new `Start`.
/// Returns a request to queue for the outer loop (a restarted session).
fn run_stream(
    cfg: &Config,
    rx: &Receiver<TinyAsrRequest>,
    event_tx: &Sender<Event>,
    models: &mut Option<tinyasr::Models>,
    id: u64,
) -> Option<TinyAsrRequest> {
    if let Err(e) = ensure_models(cfg, models) {
        let _ = event_tx.send(Event::StreamingFinished { id, result: Err(e) });
        return None;
    }
    let mut out = StreamOutput::default();
    let end = {
        let models_ref = models.as_ref().expect("model loaded");
        match create_session(models_ref, cfg) {
            Ok(mut session) => stream_session(&mut session, id, rx, event_tx, &mut out),
            Err(e) => {
                let _ = event_tx.send(Event::StreamingFinished { id, result: Err(e) });
                return None;
            }
        }
    };
    match end {
        StreamEnd::Restart(request) => Some(request),
        StreamEnd::Unload => {
            if models.take().is_some() {
                eprintln!("palique: tinyasr model released after engine switch");
            }
            None
        }
        StreamEnd::Finished | StreamEnd::Disconnected => None,
    }
}

fn stream_session(
    session: &mut tinyasr::Session<'_>,
    id: u64,
    rx: &Receiver<TinyAsrRequest>,
    event_tx: &Sender<Event>,
    out: &mut StreamOutput,
) -> StreamEnd {
    loop {
        match rx.recv() {
            Ok(TinyAsrRequest::Chunk {
                id: chunk_id,
                samples,
            }) => {
                if chunk_id != id {
                    continue;
                }
                let events = session.push(&samples);
                dispatch_events(events, id, out, event_tx);
            }
            Ok(TinyAsrRequest::Finish { id: finish_id }) => {
                if finish_id != id {
                    continue;
                }
                let events = session.finish();
                dispatch_events(events, id, out, event_tx);
                let result = if out.total.trim().is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(out.total.clone()))
                };
                let _ = event_tx.send(Event::StreamingFinished { id, result });
                return StreamEnd::Finished;
            }
            Ok(TinyAsrRequest::Unload) => {
                let _ = event_tx.send(Event::StreamingFinished {
                    id,
                    result: Err("streaming session stopped by engine switch".into()),
                });
                return StreamEnd::Unload;
            }
            Ok(TinyAsrRequest::Start { id: next_id }) => {
                let _ = event_tx.send(Event::StreamingFinished {
                    id,
                    result: Err("streaming session restarted".into()),
                });
                return StreamEnd::Restart(TinyAsrRequest::Start { id: next_id });
            }
            Ok(TinyAsrRequest::Transcribe { reply, .. }) => {
                let _ = reply.send(Err(
                    "the transcription engine is busy with a streaming session".into(),
                ));
            }
            Err(_) => return StreamEnd::Disconnected,
        }
    }
}

fn dispatch_events(
    events: Vec<tinyasr::Event>,
    id: u64,
    out: &mut StreamOutput,
    event_tx: &Sender<Event>,
) {
    for event in events {
        match event {
            tinyasr::Event::Commit(words) => {
                let start = out.total.len();
                append_words(&mut out.total, &words);
                if out.total.len() > start {
                    let text = out.total[start..].to_string();
                    let _ = event_tx.send(Event::StreamingCommit { id, text });
                }
                if !out.last_pending.is_empty() {
                    out.last_pending.clear();
                    let _ = event_tx.send(Event::StreamingPreview {
                        id,
                        pending: String::new(),
                    });
                }
            }
            tinyasr::Event::Partial { open, tail } => {
                let mut pending = String::new();
                append_words(&mut pending, &open);
                append_words(&mut pending, &tail);
                if pending != out.last_pending {
                    out.last_pending = pending.clone();
                    let _ = event_tx.send(Event::StreamingPreview { id, pending });
                }
            }
            tinyasr::Event::Replace(_) | tinyasr::Event::Eou { .. } => {}
        }
    }
}

/// Picks the model's own language code for the configured language: exact match
/// (case-insensitive, `-`/`_` alike), base-code match, and aliases for
/// Norwegian Bokmål/Nynorsk (`nb`/`nn`, named `no-Bokmål`/`no-Nynorsk` in the
/// pack). Falls back to the configured code so tinyasr reports its own error.
fn resolve_language(language: &str, langs: &[&str]) -> String {
    let norm = |s: &str| s.trim().replace('_', "-").to_ascii_lowercase();
    let want = norm(language);
    if let Some(code) = langs.iter().find(|c| norm(c) == want) {
        return (*code).to_string();
    }
    let base = want.split('-').next().unwrap_or("");
    if let Some(code) = langs
        .iter()
        .find(|c| norm(c).split('-').next() == Some(base))
    {
        return (*code).to_string();
    }
    let needle = match base {
        "nb" => Some("bokm"),
        "nn" => Some("nynorsk"),
        _ => None,
    };
    if let Some(needle) = needle
        && let Some(code) = langs.iter().find(|c| {
            let code = norm(c);
            code.split('-').next() == Some("no") && code.contains(needle)
        })
    {
        return (*code).to_string();
    }
    language.to_string()
}

/// Joins TinyASR words into plain text: a space between words unless the word
/// asks to be attached (`join`, used for scripts without spaces between units).
fn append_words(text: &mut String, words: &[tinyasr::Word]) {
    for w in words {
        if !w.text.is_empty() && !text.is_empty() && !w.join {
            text.push(' ');
        }
        text.push_str(&w.text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, join: bool) -> tinyasr::Word {
        tinyasr::Word {
            text: text.into(),
            start: 0.0,
            end: 0.0,
            join,
        }
    }

    #[test]
    fn resolves_configured_language_against_model_codes() {
        let nordic = ["nl", "sv", "no-Bokmål", "no-Nynorsk", "da", "is", "af"];
        assert_eq!(resolve_language("nb", &nordic), "no-Bokmål");
        assert_eq!(resolve_language("nn", &nordic), "no-Nynorsk");
        assert_eq!(resolve_language("no", &nordic), "no-Bokmål");
        assert_eq!(resolve_language("SV", &nordic), "sv");
        assert_eq!(resolve_language("es-MX", &["en", "es", "it", "pt"]), "es");
        assert_eq!(resolve_language("zh_Hant", &["zh", "en"]), "zh");
        assert_eq!(resolve_language("ca", &["en", "es"]), "ca");
    }

    #[test]
    fn joins_words_with_spaces_unless_join_is_set() {
        let mut text = String::new();
        append_words(&mut text, &[word("Hola", false), word("mundo.", false)]);
        append_words(&mut text, &[word("¿Qué", false), word("tal?", false)]);
        assert_eq!(text, "Hola mundo. ¿Qué tal?");

        let mut cjk = String::new();
        append_words(&mut cjk, &[word("你", false), word("好", true)]);
        assert_eq!(cjk, "你好");
    }

    #[test]
    fn threads_use_config_or_available_cores() {
        let mut cfg = Config::default();
        assert!(cpu_threads(&cfg) >= 1);
        cfg.tinyasr.threads = 1;
        assert_eq!(cpu_threads(&cfg), 1);
        cfg.tinyasr.threads = 3;
        assert_eq!(cpu_threads(&cfg), 3);
    }

    #[test]
    fn streams_commits_and_partials() {
        let (tx, rx) = mpsc::channel();
        let mut out = StreamOutput::default();
        dispatch_events(
            vec![tinyasr::Event::Commit(vec![
                word("Hola", false),
                word("mundo.", false),
            ])],
            7,
            &mut out,
            &tx,
        );
        dispatch_events(
            vec![tinyasr::Event::Commit(vec![word("Adiós.", false)])],
            7,
            &mut out,
            &tx,
        );
        dispatch_events(
            vec![tinyasr::Event::Partial {
                open: vec![word("qué", false)],
                tail: vec![word("tal", false)],
            }],
            7,
            &mut out,
            &tx,
        );

        match rx.try_recv().expect("first commit") {
            Event::StreamingCommit { id: 7, text } => assert_eq!(text, "Hola mundo."),
            _ => panic!("unexpected event"),
        }
        match rx.try_recv().expect("second commit") {
            Event::StreamingCommit { id: 7, text } => assert_eq!(text, " Adiós."),
            _ => panic!("unexpected event"),
        }
        match rx.try_recv().expect("preview") {
            Event::StreamingPreview { id: 7, pending } => assert_eq!(pending, "qué tal"),
            _ => panic!("unexpected event"),
        }
        assert_eq!(out.total, "Hola mundo. Adiós.");
    }
}
