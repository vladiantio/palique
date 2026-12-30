# TinyASR batch backend

Palique already has Whisper (record, then transcribe; whisper.cpp) and Nemotron
(streaming; NeMo-Speech.cpp). A third backend adds a lightweight CPU-only batch
option: `engine.backend = "tinyasr"` records and transcribes on stop like
Whisper, using TinyASR INT4 Zipformer models (~30–38 MiB each, ~100–120 MiB RAM).

TinyASR recognizes exactly one language and never auto-detects. The configured
`language` selects one of the 38 published model packs (dedicated packs win over
shared ones; `en` → `en-es-it-pt`). `language = "auto"` and codes without a pack
are rejected in `Config::validate`. A pack can cover several languages, but the
configured code is passed to TinyASR as the single recognition language.

The crate on crates.io (`0.1.0`) is GPL-3.0-or-later and carries the older API;
the GitHub `main` is Apache-2.0 with API version 10 (`Models::load_file`,
strict single-language `Transcription::new` with `push`/`finish`) and is not
published. Since the upstream repository also holds ~2 GB of model files (making
a Cargo `git` dependency impractical), the library is vendored at commit
`c2e03f26442ab2e4b9e14c3919a85eede2f86d84` in `vendor/tinyasr/` as a path
dependency; see `vendor/tinyasr/PROVENANCE.md`. Only batch mode is wired now;
TinyASR `Session` streaming remains a possible later addition without touching
Nemotron.

Models come from `huggingface.co/TelegramMessenger/TinyASR`: `<pack>.tzf.gz`
and `silero_vad.onnx.gz` (the VAD is required by `Models::load_file`). They are
downloaded on demand with `curl`, decompressed with `flate2` (pure Rust), and
the `.gz` files removed, under `~/.local/share/palique/models/tinyasr/`.
`palique model download`, `palique setup`, and the first dictation with voice
ensure them; changing language keeps old packs.

TinyASR runs on CPU only: `model.device` is ignored and logged. `set_threads`
uses all available logical cores and the full-context pass uses the default beam
width (4); `tinypar` paragraphing is not loaded. Lazy loading and
`model.idle_unload_secs` unloading mirror the other engines. `src/tinyasr.rs`
owns its thread and channel; the controller routes batch requests by backend
and `src/engine.rs` (Whisper) is untouched.
