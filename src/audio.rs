//! Microphone capture with `pw-record` (PipeWire) and audio utilities.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use crate::config;

pub const SAMPLE_RATE: usize = 16_000;
/// Samples per level frame for the HUD (20 ms).
pub const RMS_FRAME_SAMPLES: usize = SAMPLE_RATE / 50;
/// Audio chunk size pushed to the streaming engine (80 ms).
pub const STREAM_CHUNK_SAMPLES: usize = SAMPLE_RATE * 80 / 1000;

pub type ChunkSink = Box<dyn FnMut(Vec<f32>) + Send>;

/// Splits s16le PCM into mono `f32` chunks and hands them to the streaming engine.
struct StreamChunker {
    sink: Option<ChunkSink>,
    pending_low: Option<u8>,
    samples: Vec<f32>,
}

impl StreamChunker {
    fn new(sink: Option<ChunkSink>) -> Self {
        Self {
            sink,
            pending_low: None,
            samples: Vec::with_capacity(STREAM_CHUNK_SAMPLES),
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        if self.sink.is_none() {
            return;
        }
        for &byte in bytes {
            let Some(low) = self.pending_low.take() else {
                self.pending_low = Some(byte);
                continue;
            };
            let sample = i16::from_le_bytes([low, byte]) as f32 / 32768.0;
            self.samples.push(sample);
            if self.samples.len() == STREAM_CHUNK_SAMPLES {
                self.emit();
            }
        }
    }

    fn flush(&mut self) {
        if !self.samples.is_empty() {
            self.emit();
        }
    }

    fn emit(&mut self) {
        if let Some(sink) = self.sink.as_mut() {
            let samples =
                std::mem::replace(&mut self.samples, Vec::with_capacity(STREAM_CHUNK_SAMPLES));
            sink(samples);
        }
    }
}

/// Converts s16le PCM into per-frame RMS and sends it to the HUD (amplitude only).
struct LevelMeter {
    tx: Option<Sender<f32>>,
    pending_low: Option<u8>,
    sum_sq: f64,
    samples: usize,
}

impl LevelMeter {
    fn new(tx: Option<Sender<f32>>) -> Self {
        Self {
            tx,
            pending_low: None,
            sum_sq: 0.0,
            samples: 0,
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        if self.tx.is_none() {
            return;
        }
        for &byte in bytes {
            let Some(low) = self.pending_low.take() else {
                self.pending_low = Some(byte);
                continue;
            };
            let sample = i16::from_le_bytes([low, byte]) as f32 / 32768.0;
            self.sum_sq += (sample as f64) * (sample as f64);
            self.samples += 1;
            if self.samples == RMS_FRAME_SAMPLES {
                let rms = (self.sum_sq / RMS_FRAME_SAMPLES as f64).sqrt() as f32;
                if let Some(tx) = &self.tx {
                    let _ = tx.send(rms);
                }
                self.sum_sq = 0.0;
                self.samples = 0;
            }
        }
    }
}

/// Recording in progress. Audio lives only in memory (never written to disk).
pub struct Recorder {
    child: Child,
    reader: Option<JoinHandle<Vec<u8>>>,
}

impl Recorder {
    pub fn start(
        device: &str,
        level_tx: Option<Sender<f32>>,
        chunk_sink: Option<ChunkSink>,
    ) -> Result<Self, String> {
        let mut cmd = Command::new("pw-record");
        cmd.args([
            "--raw",
            "--rate",
            &SAMPLE_RATE.to_string(),
            "--channels",
            "1",
            "--format",
            "s16",
        ]);
        let device = device.trim();
        if !device.is_empty() {
            cmd.args(["--target", device]);
        }
        cmd.arg("-");
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("could not run pw-record: {e}"))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or("pw-record did not open standard output")?;
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let streaming = chunk_sink.is_some();
            let mut chunker = StreamChunker::new(chunk_sink);
            let mut chunk = [0u8; 8192];
            let mut meter = LevelMeter::new(level_tx);
            loop {
                match stdout.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        if !streaming {
                            buf.extend_from_slice(&chunk[..n]);
                        }
                        meter.push(&chunk[..n]);
                        chunker.push(&chunk[..n]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            chunker.flush();
            buf
        });
        Ok(Self {
            child,
            reader: Some(reader),
        })
    }

    fn shutdown(&mut self) -> Vec<u8> {
        let _ = self.child.kill();
        let _ = self.child.wait();
        match self.reader.take() {
            Some(handle) => handle.join().unwrap_or_default(),
            None => Vec::new(),
        }
    }

    /// Stops the recording and returns the samples as mono `f32` at 16 kHz.
    /// In streaming mode the samples were already handed to the sink, so it returns empty.
    pub fn stop(mut self) -> Vec<f32> {
        let bytes = self.shutdown();
        pcm_s16le_to_f32(&bytes)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

pub fn pcm_s16le_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
        .collect()
}

/// Energy gate: is there enough voice in the recording?
/// Avoids loading the model and transcribing silence/noise (and its hallucinations).
pub fn has_speech(samples: &[f32]) -> bool {
    const FRAME: usize = SAMPLE_RATE / 50; // 20 ms
    // Normal speech exceeds 0.03 RMS; clicks/background noise are around 0.0002–0.01.
    const RMS_THRESHOLD: f32 = 0.015;
    const VOICED_FRAMES_REQUIRED: usize = 10; // 200 ms of voice
    let mut voiced = 0usize;
    for frame in samples.chunks_exact(FRAME) {
        let energy: f32 = frame.iter().map(|s| s * s).sum();
        let rms = (energy / FRAME as f32).sqrt();
        if rms > RMS_THRESHOLD {
            voiced += 1;
            if voiced >= VOICED_FRAMES_REQUIRED {
                return true;
            }
        }
    }
    false
}

pub enum Beep {
    Start,
    Stop,
}

/// Optional short beep (config `audio.beep`), played with `pw-play`.
pub fn play_beep(kind: Beep) {
    const START: &[u8] = include_bytes!("../assets/beep_start.wav");
    const STOP: &[u8] = include_bytes!("../assets/beep_stop.wav");
    let Ok(dir) = config::ensure_runtime_dir() else {
        return;
    };
    let (name, data) = match kind {
        Beep::Start => ("beep_start.wav", START),
        Beep::Stop => ("beep_stop.wav", STOP),
    };
    let path = dir.join(name);
    if !path.exists() && std::fs::write(&path, data).is_err() {
        return;
    }
    let mut cmd = Command::new("pw-play");
    cmd.arg(&path);
    crate::util::spawn_detached(cmd);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constant_frames(frames: usize, amp: f32) -> Vec<f32> {
        let frame_len = SAMPLE_RATE / 50;
        let mut out = Vec::with_capacity(frames * frame_len);
        for i in 0..frames * frame_len {
            // Alternating square wave so the RMS is ~amp.
            out.push(if i % 2 == 0 { amp } else { -amp });
        }
        out
    }

    #[test]
    fn converts_pcm_s16le() {
        let bytes = [0x00, 0x00, 0x00, 0x40, 0x00, 0xC0]; // 0.0, 0.5, -0.5
        let f = pcm_s16le_to_f32(&bytes);
        assert_eq!(f.len(), 3);
        assert!((f[0] - 0.0).abs() < 1e-6);
        assert!((f[1] - 0.5).abs() < 1e-6);
        assert!((f[2] + 0.5).abs() < 1e-6);
    }

    #[test]
    fn speech_gate_blocks_silence_and_noise() {
        assert!(!has_speech(&[]));
        assert!(!has_speech(&vec![0.0; SAMPLE_RATE]));
        // Typical background noise (~0.0004 RMS): does not pass.
        assert!(!has_speech(&constant_frames(50, 0.0004)));
        // Short 180 ms burst: below the required 200 ms.
        assert!(!has_speech(&constant_frames(9, 0.1)));
    }

    #[test]
    fn speech_gate_accepts_voice() {
        assert!(has_speech(&constant_frames(10, 0.1)));
        assert!(has_speech(&constant_frames(40, 0.05)));
    }

    #[test]
    fn stream_chunker_splits_frames_and_flushes_tail() {
        use std::sync::mpsc;
        let (tx, rx) = mpsc::channel();
        let mut chunker = StreamChunker::new(Some(Box::new(move |samples| {
            let _ = tx.send(samples);
        })));
        let mut pcm = Vec::new();
        for i in 0..(STREAM_CHUNK_SAMPLES + 100) {
            let sample: i16 = if i % 2 == 0 { 16_384 } else { -16_384 };
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
        // Split at odd byte boundaries to test carry-over.
        chunker.push(&pcm[..7]);
        chunker.push(&pcm[7..STREAM_CHUNK_SAMPLES * 2]);
        chunker.push(&pcm[STREAM_CHUNK_SAMPLES * 2..]);
        chunker.flush();
        let chunks: Vec<Vec<f32>> = rx.try_iter().collect();
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].len(), STREAM_CHUNK_SAMPLES);
        assert_eq!(chunks[1].len(), 100);
        assert!((chunks[0][0] - 0.5).abs() < 1e-6);
        assert!((chunks[1][0].abs() - 0.5).abs() < 1e-3);
    }

    #[test]
    fn level_meter_emits_rms_per_frame() {
        use std::sync::mpsc;
        let (tx, rx) = mpsc::channel();
        let mut meter = LevelMeter::new(Some(tx));
        let mut frame = Vec::new();
        for i in 0..RMS_FRAME_SAMPLES {
            let sample: i16 = if i % 2 == 0 { 16_384 } else { -16_384 };
            frame.extend_from_slice(&sample.to_le_bytes());
        }
        let mut two_frames = frame.clone();
        two_frames.extend_from_slice(&frame);
        // Split at odd boundaries to test byte carry-over.
        meter.push(&two_frames[..7]);
        meter.push(&two_frames[7..500]);
        meter.push(&two_frames[500..]);
        let first = rx.recv().unwrap();
        let second = rx.recv().unwrap();
        assert!((first - 0.5).abs() < 1e-3);
        assert!((second - 0.5).abs() < 1e-3);
        assert!(rx.try_recv().is_err());
    }
}
