//! TinyASR batch engine on its own thread: lazy model loading, inference
//! (full-context pass over the finished recording), and release after
//! inactivity. TinyASR runs on CPU only, so `model.device` is ignored.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use crate::config::{self, Config};

pub enum TinyAsrRequest {
    Transcribe {
        samples: Vec<f32>,
        reply: Sender<Result<Option<String>, String>>,
    },
    /// Releases the loaded model immediately (used when switching engines).
    Unload,
}

/// Starts the TinyASR engine thread. The model is loaded on the first request
/// and released after `model.idle_unload_secs` seconds without work.
pub fn spawn_engine(cfg: Config) -> (Sender<TinyAsrRequest>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || engine_loop(cfg, rx));
    (tx, handle)
}

fn engine_loop(cfg: Config, rx: Receiver<TinyAsrRequest>) {
    let idle = Duration::from_secs(cfg.model.idle_unload_secs);
    let mut models: Option<tinyasr::Models> = None;

    loop {
        let msg = if idle.is_zero() {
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
                            cfg.model.idle_unload_secs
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
            Some(TinyAsrRequest::Unload) => {
                if models.take().is_some() {
                    eprintln!("palique: tinyasr model released after engine switch");
                }
            }
            None => {}
        }
    }
}

fn cpu_threads() -> usize {
    thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .max(1)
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
    models.set_threads(cpu_threads());
    eprintln!(
        "palique: tinyasr model {pack} loaded (CPU, tinyasr {}; model.device ignored)",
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
    if models_slot.is_none() {
        *models_slot = Some(load_models(cfg)?);
    }
    let models = models_slot.as_ref().expect("model loaded");
    let langs = models.langs();
    let language = resolve_language(cfg.language.trim(), &langs);
    let mut tr = tinyasr::Transcription::new(models, &language, tinyasr::DEFAULT_BEAM)
        .map_err(|e| format!("tinyasr ({pack}): {e}"))?;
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
}
