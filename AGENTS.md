# AGENTS.md

Palique: local voice dictation (Wayland) with Whisper on GPU/CPU, a tray icon, and delivery at the cursor or on the clipboard.

## Where to look

- **Before changing code, CLI, configuration, or installation**: `README.md` (usage, config, architecture, and development).
- **When naming concepts in code, docs, or messages**: use the terms from `GLOSSARY.md` (Dictation, Recording, Transcription, Delivery, Cursor insertion, Clipboard fallback, Service, State) and avoid the aliases in `_Avoid_`.
- **Before changing an architecture decision or if you doubt the reason for an existing one**: `docs/adr/`.

## Repo rules

- **Commits**: messages follow Conventional Commits (`type(scope)?: lowercase description`, e.g., `feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `chore:`), with an optional body after a blank line.
- **No `sudo` in any step**: binary, config, model, cache, and socket live in user space (XDG).
- **Privacy**: audio and transcriptions are never written to disk or appear in logs; only the last transcription lives in memory.
- **Lightweight**: no GTK, Python, or heavy runtimes. Capture with `pw-record`, clipboard with `wl-copy`, notifications with `notify-send`, model download with `curl`. New dependencies only if they make up for their weight.
- **User's niri config**: do not edit `~/.config/niri` unless asked; only `./install.sh` without `--no-niri` does it (idempotent, `.bak`, and `niri validate`).
- **Duplicated config template**: `DEFAULT_CONFIG_TOML` in `src/config.rs` and the heredoc in `install.sh` must match (there is a test for the Rust one).
- **Third-party licenses**: regenerate `THIRD_PARTY_LICENSES.md` with `python3 tools/gen_third_party_licenses.py` after changing dependencies, `vendor/`, or `protocols/` (canonical texts live in `tools/licenses/`).
- **Icons and beeps**: edit in `tools/gen_icons.py` and regenerate with `python3 tools/gen_icons.py`; do not touch `assets/` by hand.
- **Injector (`src/inject.rs`)**: the temporary keymap must be opened read+write (the compositor `mmap`s it with `PROT_READ`); if insertion fails, copy to the clipboard.

## Build and test

- Recommended build and installation: `./install.sh --no-niri` (detects CUDA, sets `CMAKE_CUDA_ARCHITECTURES` based on the GPU, and `WHISPER_DONT_GENERATE_BINDINGS=1`). CPU only: `PALIQUE_CUDA=0 ./install.sh --no-niri`.
- Manual CUDA build: export `CMAKE_CUDA_ARCHITECTURES` (e.g., `75`) and `WHISPER_DONT_GENERATE_BINDINGS=1`, and use `--release --features cuda`; the first build takes several minutes.
- Unit tests: `cargo test` (a separate `CARGO_TARGET_DIR` works to avoid recompiling whisper.cpp in debug inside `target/`).
- Manual tests without tray: `PALIQUE_NO_TRAY=1 palique service run`; for simulated audio, prepend a fake `pw-record` to `PATH` that emits s16le 16 kHz mono PCM. Use `--clipboard` or your own test window: a dictation targeting the cursor types into the real focused window.
- Service log: `$XDG_RUNTIME_DIR/palique/service.log`.
