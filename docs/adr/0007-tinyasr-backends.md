# TinyASR batch and streaming backends

Palique already has Whisper (record, then transcribe; whisper.cpp) and Nemotron
(streaming; NeMo-Speech.cpp). TinyASR adds two lightweight CPU-only options
using INT4 Zipformer models (~30–38 MiB each, ~100–120 MiB RAM):
`engine.backend = "tinyasr"` records and transcribes on stop like Whisper
(`Transcription`), and `engine.backend = "tinyasr-stream"` transcribes live
while you speak (`Session`). Both are separate engines in the tray menu and
Nemotron remains intact.

TinyASR recognizes exactly one language and never auto-detects. The configured
`language` selects one of the 38 published model packs (dedicated packs win over
shared ones; `en` → `en-es-it-pt`). `language = "auto"` and codes without a pack
are rejected in `Config::validate` for both TinyASR backends. A pack can cover
several languages, but the configured code is resolved against the model's own
codes and passed to TinyASR as the single recognition language.

The crate on crates.io (`0.1.0`) is GPL-3.0-or-later and carries the older API;
the GitHub `main` is Apache-2.0 with API version 10 (`Models::load_file`,
strict single-language `Transcription::new` / `Session::new`) and is not
published. Since the upstream repository also holds ~2 GB of model files (making
a Cargo `git` dependency impractical), the library is vendored at commit
`c2e03f26442ab2e4b9e14c3919a85eede2f86d84` in `vendor/tinyasr/` as a path
dependency; see `vendor/tinyasr/PROVENANCE.md`.

Models come from `huggingface.co/TelegramMessenger/TinyASR`: `<pack>.tzf.gz`
and `silero_vad.onnx.gz` (the VAD is required by `Models::load_file`). They are
downloaded on demand with `curl`, decompressed with `flate2` (pure Rust), and
the `.gz` files removed, under `~/.local/share/palique/models/tinyasr/`.
`palique model download`, `palique setup`, and the first dictation with voice
ensure them; changing language keeps old packs. Both backends share the pack and
VAD.

TinyASR runs on CPU only: `engine.device` is ignored and logged. The `[tinyasr]`
section configures both backends: `beam` (1–8, default 4, for `Transcription`
and `Session`), `threads` (0 = all available logical cores, up to 256; `1` =
one thread), `low_cpu` (streaming sessions only, default false) and `hotwords`
(non-empty phrases passed trimmed to `set_context_phrases` with the default
score in both modes). Defaults keep the original behavior; `tinypar`
paragraphing and `tinylid` language detection are not loaded. Lazy loading and
`engine.idle_unload_secs` unloading mirror the other engines. `src/tinyasr.rs`
owns one thread, one request channel and one loaded `Models` shared by both
backends: batch requests use `Transcription`, streaming requests use `Session`
and emit the controller's existing `StreamingPreview` / `StreamingCommit` /
`StreamingFinished` events. Switching between `tinyasr` and `tinyasr-stream`
keeps the model loaded; switching to Whisper or Nemotron unloads it, and
`src/engine.rs` (Whisper) and `src/streaming.rs` (Nemotron) are untouched.

TinyASR streaming uses its native `Commit` results (per sentence or utterance
from its end-of-turn head or 3 s of silence) as `StreamingCommit`; there is no
LocalAgreement layer. `Partial { open, tail }` words feed the HUD preview.
`finish()` flushes the final commit, and delivery, clipboard target, mid-stream
cursor fallback and tray states reuse the existing streaming flow. The
`[nemotron]` settings (`model`, `chunk_ms`, `endpoint_ms`) apply only to
Nemotron; TinyASR streaming uses its internal constants and the `[tinyasr]`
options above.
