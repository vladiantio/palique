//! Microphone capture with `pw-record` (PipeWire) and audio utilities.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;

use crate::config;

pub const SAMPLE_RATE: usize = 16_000;

/// Recording in progress. Audio lives only in memory (never written to disk).
pub struct Recorder {
    child: Child,
    reader: Option<JoinHandle<Vec<u8>>>,
}

impl Recorder {
    pub fn start(device: &str) -> Result<Self, String> {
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
        let mut stdout = child.stdout.take().ok_or("pw-record did not open standard output")?;
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match stdout.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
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
}
