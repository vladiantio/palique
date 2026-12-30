//! Whisper engine on its own thread: lazy model loading, inference, and
//! release after inactivity.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::config::{self, Config, ModelDevice};

pub enum EngineRequest {
    Transcribe {
        samples: Vec<f32>,
        reply: Sender<Result<Option<String>, String>>,
    },
    /// Releases the loaded model immediately (used when switching engines).
    Unload,
}

/// Starts the engine thread. The model is loaded on the first request and
/// released after `engine.idle_unload_secs` seconds without work.
pub fn spawn_engine(cfg: Config) -> (Sender<EngineRequest>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || engine_loop(cfg, rx));
    (tx, handle)
}

fn engine_loop(cfg: Config, rx: Receiver<EngineRequest>) {
    // Silence whisper.cpp/ggml internal logs (they do not include content, but they are noise).
    whisper_rs::install_logging_hooks();

    let idle = Duration::from_secs(cfg.engine.idle_unload_secs);
    let mut ctx: Option<WhisperContext> = None;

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
                    if ctx.take().is_some() {
                        eprintln!(
                            "palique: model released after {} s of inactivity",
                            cfg.engine.idle_unload_secs
                        );
                    }
                    None
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        };

        match msg {
            Some(EngineRequest::Transcribe { samples, reply }) => {
                let result = transcribe(&mut ctx, &cfg, &samples);
                let _ = reply.send(result);
            }
            Some(EngineRequest::Unload) => {
                if ctx.take().is_some() {
                    eprintln!("palique: model released after engine switch");
                }
            }
            None => {}
        }
    }
}

fn cpu_threads() -> i32 {
    thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 8) as i32
}

fn load_context(cfg: &Config) -> Result<WhisperContext, String> {
    let path = config::model_path(&cfg.whisper.model);
    if !path.is_file() {
        return Err(format!(
            "model not found at {}; run `palique model download`",
            path.display()
        ));
    }
    let path_str = path
        .to_str()
        .ok_or("the model path is not UTF-8")?
        .to_string();

    let attempt = |use_gpu: bool| -> Result<WhisperContext, String> {
        let mut params = WhisperContextParameters::new();
        params.use_gpu(use_gpu);
        WhisperContext::new_with_params(&path_str, params).map_err(|e| e.to_string())
    };

    let try_gpu = matches!(cfg.engine.device, ModelDevice::Auto | ModelDevice::Cuda);
    match attempt(try_gpu) {
        Ok(ctx) => {
            eprintln!(
                "palique: model {} loaded ({})",
                cfg.whisper.model,
                if try_gpu { "GPU if available" } else { "CPU" }
            );
            Ok(ctx)
        }
        Err(first) => {
            if cfg.engine.device == ModelDevice::Auto && try_gpu {
                eprintln!(
                    "palique: failed to load the model on GPU ({first}); retrying on CPU"
                );
                attempt(false).map_err(|e| format!("could not load the model: {e}"))
            } else {
                Err(format!("could not load the model: {first}"))
            }
        }
    }
}

fn transcribe(
    ctx_slot: &mut Option<WhisperContext>,
    cfg: &Config,
    samples: &[f32],
) -> Result<Option<String>, String> {
    if samples.is_empty() {
        return Ok(None);
    }
    if ctx_slot.is_none() {
        *ctx_slot = Some(load_context(cfg)?);
    }
    let ctx = ctx_slot.as_ref().expect("context loaded");
    let mut state = ctx
        .create_state()
        .map_err(|e| format!("could not create Whisper state: {e}"))?;

    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_n_threads(cpu_threads());
    params.set_translate(false);
    params.set_language(cfg.language_opt());
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_suppress_blank(true);
    params.set_no_context(true);

    state
        .full(params, samples)
        .map_err(|e| format!("Whisper failure: {e}"))?;

    let mut parts: Vec<String> = Vec::new();
    for i in 0..state.full_n_segments() {
        let Some(seg) = state.get_segment(i) else {
            continue;
        };
        if seg.no_speech_probability() > 0.8 {
            continue;
        }
        let text = seg
            .to_str_lossy()
            .map_err(|e| format!("invalid segment: {e}"))?;
        let text = text.trim();
        if !text.is_empty() {
            parts.push(text.to_string());
        }
    }

    let joined = parts.join(" ");
    if joined.is_empty() {
        Ok(None)
    } else {
        Ok(Some(joined))
    }
}
