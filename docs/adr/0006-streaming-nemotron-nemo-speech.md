# Streaming backend: Nemotron 3.5 over NeMo-Speech.cpp

Palique's Whisper engine is batch-only: it records the whole dictation and
transcribes when recording stops. Real-time streaming needs a cache-aware ASR
model and a runtime that can consume 80 ms chunks incrementally without a
Python/PyTorch stack.

NVIDIA's `nemotron-3.5-asr-streaming-0.6b` was chosen because it is cache-aware,
multilingual (Spanish `es-ES`/`es-US` included), supports 80–1120 ms streaming
latency presets and fits the target GTX 1650 (4 GB VRAM): its Q8_0 GGUF is
about 742 MB. The buffered `nemotron-labs-unified-asr-0.6b` is more accurate at
some latencies but recomputes 5.6 s of left context per chunk and its ONNX
export is FP32 (~2.5 GB), which is a poor fit for 4 GB. Parakeet-TDT-0.6B-v3 is
offline-only and would require simulated streaming.

NeMo-Speech.cpp is NVIDIA's native runtime for this model family. Its pinned
prebuilt CUDA archive (v0.3.1, Turing compute capability 7.5 supported) is
downloaded into `~/.local/share/palique/nemo-speech/` by `install.sh`; it also
works on CPU as a fallback. Palique loads `libnemo_speech_asr_c.so` with
`dlopen` through a small handwritten FFI module (`src/nemo.rs`) using the stable
C ABI, so builds and unit tests do not require the runtime and Whisper remains
selectable as the `whisper` backend.

Delivery semantics: committed fragments are typed at the cursor while speaking
(LocalAgreement-2 over consecutive partial hypotheses, plus `is_final` flushes
on silence endpointing). Committed text is never retracted (no Backspace).
Pending text is shown in the HUD; clipboard target copies once at the end; a
mid-stream cursor failure stops recording, flushes, and copies the full
accumulated transcription to the clipboard.
