# Palique

Local, offline voice dictation for Linux (Wayland/niri): speak into the
microphone, Whisper transcribes with local models on GPU or CPU, and the text is
inserted at the cursor position or copied to the clipboard. Two optional
streaming backends (Nemotron 3.5 over NeMo-Speech.cpp and TinyASR) type stable
text at the cursor while you speak, and a lightweight TinyASR batch backend
transcribes with small CPU-only models after recording stops. A tray icon shows
the state (idle, recording, streaming, transcribing, ready, or error).

## Features

- **Offline**: Whisper (whisper.cpp) and TinyASR statically linked into the
  binary, plus optional streaming backends based on Nemotron 3.5 ASR Streaming
  and TinyASR; models are downloaded once and everything else works without a
  network.
- **Streaming mode (optional)**: `engine.backend = "nemotron"` uses the
  cache-aware Nemotron 3.5 model through the NeMo-Speech.cpp C API. Words are
  committed with LocalAgreement-2 as they stabilize (never retracted), utterance
  endings are finalized on silence (`nemotron.endpoint_ms`), and the pending
  text is shown in the HUD while streaming. The runtime is loaded dynamically
  from user space, so no Python or system packages are needed.
- **TinyASR streaming (optional)**: `engine.backend = "tinyasr-stream"` uses a
  TinyASR `Session` on CPU. Its native `Commit` results are typed at the cursor
  when a sentence or utterance is finalized (end of turn or trailing silence),
  and the pending hypothesis (`open` + `tail`) is shown in the HUD. It reuses
  the same language pack and Silero VAD as the `tinyasr` batch backend.
- **Lightweight**: a single executable for Whisper (~55 MB with CUDA for one
  architecture; ~4 MB in CPU-only builds), no Python, no GTK, and no heavy
  daemons. The Nemotron streaming backend loads the NeMo-Speech.cpp runtime
  (installed in user space by `install.sh`) only when needed.
  Models are loaded on the first dictation and released from GPU/RAM after
  `engine.idle_unload_secs` seconds of inactivity (0 VRAM at rest).
- **No `sudo`**: installation, configuration, model, and runtime live in user
  space.
- **Cursor or clipboard**: cursor insertion with the Wayland
  `zwp_virtual_keyboard_v1` protocol (custom injector, no `wtype` or `ydotool`);
  if insertion fails, the transcription is copied to the clipboard and a
  notification is shown.
- **SNI tray**: icon with states, contextual tooltip with the state and active
  transcription engine (Whisper, Nemotron, TinyASR, or TinyASR Streaming),
  context menu, and left click to dictate; implemented with pure D-Bus (`ksni`),
  no graphics toolkit.
- **Waveform HUD**: while recording or streaming, a Wayland overlay
  (`wlr-layer-shell`) shows a real-time waveform without stealing focus or
  clicks (during streaming it also shows the pending text); it hides when
  capture stops. Drawn in software with SHM buffers, no GTK or external
  dependencies.
- **Private**: audio and transcriptions are never written to disk; only the last
  transcription is kept in memory.

## Requirements

- Linux with Wayland (tested on niri 26.04; the virtual keyboard protocol is
  supported by niri, Sway, Hyprland, river, Wayfire, labwc, COSMIC…).
- `pw-record` and `pw-play` (PipeWire), `wl-copy` (wl-clipboard), `notify-send`
  (libnotify), and `curl` for the initial model download.
- To build: Rust (edition 2024), CMake, a C/C++ compiler, and optionally CUDA
  (`nvcc`) for the GPU backend.

## Installation

```bash
./install.sh
```

`install.sh` does not use `sudo`. It does the following:

1. Builds in release mode (with `--features cuda` if it finds `nvcc`; uses your
   GPU's CUDA architecture via `nvidia-smi` to keep the binary small).
2. Copies the binary to `~/.local/bin/palique`.
3. Creates `~/.config/palique/config.toml` if it does not exist (never
   overwrites an existing one) and the folder `~/.local/share/palique/models/`.
4. Installs the NeMo-Speech.cpp runtime in
   `~/.local/share/palique/nemo-speech/` (prebuilt CUDA archive when an NVIDIA
   GPU is detected and CUDA is enabled, otherwise CPU) and downloads the
   Nemotron 3.5 streaming model (~742 MB) into the models folder. Both are
   skipped with `PALIQUE_STREAMING=0`.
5. Adds shortcuts and autostart to the niri configuration
   (`~/.config/niri/cfg/keybinds.kdl` and `autostart.kdl`) idempotently, with a
   `.bak` backup and validation via `niri validate` (restores on failure).

If you do not want it to touch the niri configuration (or want to review it first):

```bash
./install.sh --no-niri
```

Other options:

- `PALIQUE_CUDA=0 ./install.sh` — build for CPU only (~4 MB binary, no CUDA
  dependencies; installs the CPU NeMo-Speech.cpp archive).
- `CMAKE_CUDA_ARCHITECTURES=86 ./install.sh` — set the CUDA architectures.
- `PALIQUE_STREAMING=0 ./install.sh` — do not download the NeMo-Speech.cpp
  runtime or the streaming model (Whisper-only installation).
- `PALIQUE_NEMO_VERSION=0.3.1 ./install.sh` — pin the NeMo-Speech.cpp release
  (default: `0.3.1`).

After applying the niri integration, restart the session (or run
`palique service start`) to get the tray icon.

### Shortcuts and autostart added to niri

```kdl
// >>> palique
Mod+D hotkey-overlay-title="Palique: dictate (cursor)" { spawn-sh "palique toggle --cursor"; }
Mod+Shift+D hotkey-overlay-title="Palique: dictate (clipboard)" { spawn-sh "palique toggle --clipboard"; }
// <<< palique
```

```kdl
// >>> palique
spawn-at-startup "palique" "service" "start"
// <<< palique
```

## Model

The default model is `large-v3-turbo-q5_0` (~570 MB) from
<https://huggingface.co/ggerganov/whisper.cpp>. It is downloaded automatically on
the first dictation (with a notification) to `~/.local/share/palique/models/`,
or explicitly:

```bash
palique model download   # download the configured model
palique setup            # create the default config (if missing) and download the model
```

You can use another model by changing `whisper.model` in the config (for example
`small-q5_1` or `medium-q5_0`; the file is `ggml-<name>.bin` from the same repo).

The Nemotron streaming backend uses `nvidia/nemotron-3.5-asr-streaming-0.6b` Q8_0
(`nemotron-3.5-asr-streaming-0.6b.q8_0.gguf`, ~742 MB), downloaded to the same
models folder by `install.sh` or with `palique model download` when
`engine.backend = "nemotron"`. `palique model download` and `palique setup`
download the model of the configured backend.

The TinyASR batch backend (`engine.backend = "tinyasr"`) records first and
transcribes when recording stops like Whisper, and the TinyASR streaming backend
(`engine.backend = "tinyasr-stream"`) transcribes live while you speak; both use
small INT4 Zipformer models (~30–38 MiB) on CPU only. The model pack is derived
from `language` (for example `es` or `en` → `en-es-it-pt.tzf.gz`; see
`TINYASR_PACKS` in `src/config.rs`). TinyASR recognizes exactly one language and
does not auto-detect, so `language = "auto"` and codes without a pack are
rejected. The pack and the required Silero VAD model (`silero_vad.onnx`) are
downloaded on demand from <https://huggingface.co/TelegramMessenger/TinyASR>
into `~/.local/share/palique/models/tinyasr/`, decompressed, and the `.gz` files
are removed. Both TinyASR backends share the same loaded model; `engine.device`
is ignored for them (CPU only) and `engine.idle_unload_secs` still releases the
model after inactivity. The `[nemotron]` settings apply only to Nemotron;
TinyASR streaming uses its built-in end-of-turn detection.

The `[tinyasr]` section configures both TinyASR backends:
- `beam` (1–8, default 4): beam width of the full-context pass (`1` is greedy and
  faster).
- `threads` (0–256, default 0): compute threads; `0` uses all available cores
  and `1` runs on a single thread.
- `low_cpu` (default false): reduces CPU use in streaming sessions
  (`tinyasr-stream` only).
- `hotwords` (default `[]`): words or phrases that bias recognition (names,
  jargon) in both batch and streaming modes; entries must be non-empty.

`tinypar` paragraphing and `tinylid` language detection are not used.

## Usage

- **`Mod+D`**: start or stop a dictation that inserts at the cursor.
- **`Mod+Shift+D`**: start or stop a dictation that copies to the clipboard.
- **Tray**: left click toggles a dictation with the default target; right click
  opens the menu: Start dictation / Stop recording / Stop streaming (for the
  default target), Start clipboard dictation / Stop recording / Stop streaming,
  Copy last transcription, Insert last transcription at cursor, Engine submenu
  to switch between Whisper, Nemotron, TinyASR, and TinyASR Streaming, and Quit.
  Switching engines applies immediately, unloads the previous model (except
  between the two TinyASR backends, which share it), saves `[engine] backend` to
  `config.toml`, and is disabled while a dictation is in progress.
- **Tray icon states**: idle (gray microphone), recording (red), streaming (red,
  labeled "Streaming…" and using the recording icon), transcribing (amber),
  ready (green, ~1.5 s after delivery), and error (red with "!", ~1.5 s, then
  back to idle).
- **HUD**: visible during Recording and Streaming (while streaming it also shows
  the pending text above the waveform), on all monitors or only the one specified
  in `hud.monitor`; if Wayland or the overlay is not available, a warning is
  logged and dictation keeps working.

### CLI

| Command | Description |
| --- | --- |
| `palique service start` | Start the service in the background. |
| `palique service stop` | Stop the service. |
| `palique service status` | Show whether the service is running (`running (pid N)` or `stopped`). |
| `palique service restart` | Restart the service (reloads the configuration). |
| `palique service run` | Run the service in the foreground (tray, shortcuts, and IPC). |
| `palique toggle [--cursor\|--clipboard]` | Start or stop a dictation. Without options, uses `delivery.default_target`. |
| `palique copy-last` | Copy the last transcription to the clipboard. |
| `palique type-last` | Type the last transcription at the cursor. |
| `palique setup` | Create the default configuration if missing (existing configurations are migrated) and download the configured model. |
| `palique model download` | Download the configured model. |
| `palique --version` / `--help` | Version / help. |

`toggle`, `copy-last`, and `type-last` start the service in the background if it
is not running yet. The service listens on `$XDG_RUNTIME_DIR/palique/palique.sock`
and writes its log to `$XDG_RUNTIME_DIR/palique/service.log`.

### Dictation rules

- Recording ends when toggle is pressed again or when
  `audio.max_duration_secs` is reached (5 min by default; 0 = no cap).
- If no voice is detected (energy gate), nothing is delivered and a notification
  is shown; this avoids hallucinated transcriptions on silence/noise.
- Pressing toggle while transcribing is ignored.
- The delivered transcription is the active backend's output trimmed; optionally
  a trailing space is added with `trailing_space = true`.
- **Nemotron streaming backend** (`[engine] backend = "nemotron"`): while
  recording, the HUD shows the pending (not yet typed) text above the waveform.
  Word prefixes
  shared by two consecutive partial hypotheses are committed immediately;
  `is_final` results after `nemotron.endpoint_ms` of silence commit the rest of
  each utterance, and stopping the dictation flushes the tail before delivery.
  With target `cursor`, committed fragments are typed as they stabilize and are
  never retracted (no Backspace); if cursor insertion fails mid-stream, capture
  stops and the full accumulated transcription is copied to the clipboard with
  a notification. With target `clipboard`, the transcription is copied once at
  the end. If the model is missing, it is downloaded on the first streaming
  dictation.
- **TinyASR Streaming backend** (`[engine] backend = "tinyasr-stream"`): same
  streaming delivery semantics as Nemotron (commits typed as they are finalized,
  clipboard copied once at the end, mid-stream cursor failure falls back to the
  clipboard), but commits come from TinyASR's native `Commit` events per
  sentence or utterance (no LocalAgreement) and the HUD preview is TinyASR's
  `Partial` text. TinyASR's end-of-turn detection and trailing-silence cutoff are
  internal; the `[nemotron]` keys apply only to Nemotron.

## Configuration

`~/.config/palique/config.toml` (reloaded when the service restarts: run
`palique service restart`). Options are grouped per backend: `[whisper]`,
`[nemotron]`, and `[tinyasr]`; `[engine]` selects the backend and holds the
shared model lifecycle (`idle_unload_secs`, `device`). Configurations in the old
layout (`[model]` and `[streaming]`) are migrated automatically on load:
`config.toml` is rewritten in the new layout with its values preserved, a
`config.toml.bak` backup is created first, and the original is left untouched if
the migrated config does not validate or cannot be written.

```toml
# Palique configuration

# Transcription language: "es", "en", ... or "auto" to detect it.
language = "es"

# Add a trailing space to every delivered transcription.
trailing_space = false

[audio]
# Microphone PipeWire node name or id; empty = system default microphone.
device = ""
# Safety cap per dictation, in seconds (0 = no cap).
max_duration_secs = 300
# Short beep when starting and stopping recording.
beep = false

[engine]
# Transcription backend: "whisper" (record, then transcribe), "nemotron" (streaming),
# "tinyasr" (record, then transcribe, CPU only; needs a concrete language, not "auto"),
# or "tinyasr-stream" (streaming, CPU only; needs a concrete language, not "auto").
backend = "whisper"
# Seconds of inactivity after which the model is released from GPU/RAM (0 = never release).
idle_unload_secs = 120
# Inference device: "auto" (GPU if available; otherwise CPU), "cuda", or "cpu".
# Ignored by the TinyASR backends (CPU only).
device = "auto"

[whisper]
# Whisper model from https://huggingface.co/ggerganov/whisper.cpp (ggml-<name>.bin file).
model = "large-v3-turbo-q5_0"

[nemotron]
# Nemotron 3.5 ASR Streaming model (GGUF from Hugging Face).
model = "nemotron-3.5-asr-streaming-0.6b.q8_0.gguf"
# Streaming latency in ms: 80, 160, 320, 560, or 1120.
chunk_ms = 320
# Trailing silence in ms that finalizes an utterance while streaming.
endpoint_ms = 800

[tinyasr]
# TinyASR batch and streaming options (CPU only; the model pack comes from language).
# Beam width of the full-context pass (1 = greedy, faster; 4 = default; range 1–8).
beam = 4
# Compute threads: 0 = all available cores (range 0–256; 1 = single thread).
threads = 0
# Save CPU in streaming sessions (tinyasr-stream only).
low_cpu = false
# Words or phrases to bias recognition toward (names, jargon).
hotwords = []

[delivery]
# Target of `palique toggle` with no options and of the left click in the tray:
# "cursor" or "clipboard".
default_target = "cursor"

[hud]
# Show the real-time waveform HUD during recording.
enabled = true
# Size in logical pixels (width 120–3840, height 24–512).
width = 320
height = 64
# Position: top-left, top-center, top-right, center-left, center,
# center-right, bottom-left, bottom-center, or bottom-right ("center" ignores margin).
position = "bottom-center"
# Margin in logical pixels from anchored edges (0–1000).
margin = 48
# Number of waveform bars (8–128).
bars = 36
# Monitor to show it on: empty = all; or exact output name (e.g. "DP-1").
monitor = ""
# Hexadecimal colors #RRGGBB and background opacity (0.0–1.0).
bar_color = "#E5484D"
background_color = "#000000"
background_opacity = 0.7
```

To choose a microphone, look at the available sources with `pactl list short sources`
and put its name (for example `alsa_input.pci-0000_00_1f.3.analog-stereo`) in
`audio.device`.

To enable Nemotron streaming, set `[engine] backend = "nemotron"` and restart
the service. `nemotron.chunk_ms` accepts 80, 160, 320, 560, or 1120 (lower is
more responsive, higher is slightly more accurate); `nemotron.endpoint_ms`
controls how much trailing silence finalizes an utterance. The configured
`language` is mapped to a locale prompt for Nemotron (for example `es` →
`es-ES`, `en` → `en-US`; `auto` enables automatic language detection).

## Architecture

- `src/controller.rs`: dictation state machine and event dispatch
  (IPC, tray, timers, engine results, streaming fragments and fallback).
- `src/engine.rs`: dedicated Whisper engine thread; lazy model loading,
  inference, and release after inactivity.
- `src/streaming.rs`: Nemotron streaming engine thread; lazy model loading,
  chunk processing, endpointing, and release after inactivity.
- `src/tinyasr.rs`: TinyASR engine thread shared by the batch (`Transcription`)
  and streaming (`Session`) backends; lazy model loading, full-context
  transcription on CPU, streaming commits/previews, and release after
  inactivity. The library itself is vendored in `vendor/tinyasr/` (Apache-2.0;
  see `PROVENANCE.md`).
- `src/nemo.rs`: minimal FFI to the NeMo-Speech.cpp C ABI, loaded dynamically
  from `~/.local/share/palique/nemo-speech/` (or `PALIQUE_NEMO_SDK`).
- `src/agreement.rs`: LocalAgreement-2 word prefix commits and final flush.
- `src/audio.rs`: in-memory capture with `pw-record --raw` (16 kHz mono s16),
  energy gate, 80 ms streaming chunks, and optional beeps.
- `src/hud.rs`: Wayland overlay `wlr-layer-shell` with software-drawn SHM
  buffers; amplitude history with smoothing and automatic gain, plus a bottom
  strip with the pending streaming text (8x8 bitmap font).
- `src/inject.rs`: Wayland client for the `zwp_virtual_keyboard_v1` protocol;
  generates an ephemeral XKB keymap per batch of characters and types.
- `src/clipboard.rs`: delivery via `wl-copy`.
- `src/download.rs`: resumable model download with `curl` (and `gzip`
  decompression with `flate2` for TinyASR).
- `src/tray.rs`: StatusNotifierItem and D-Bus menu with `ksni` and embedded RGBA
  icons.
- `src/ipc.rs`: line protocol over a Unix socket and lazy service startup.
- `src/config.rs`: TOML configuration and XDG paths.

Decisions are recorded in [`docs/adr/`](docs/adr/) and the domain vocabulary in
[`GLOSSARY.md`](GLOSSARY.md).

## Development

```bash
cargo build --release --features cuda   # requires CMAKE_CUDA_ARCHITECTURES and WHISPER_DONT_GENERATE_BINDINGS=1
cargo build --release                   # CPU only
cargo test                              # unit tests
python3 tools/gen_icons.py              # regenerate icons and beeps in assets/
python3 tools/gen_third_party_licenses.py  # regenerate THIRD_PARTY_LICENSES.md
```

- For tests without tray: `PALIQUE_NO_TRAY=1 palique service run`.
- For tests without HUD: `PALIQUE_NO_HUD=1 palique service run`.
- `PALIQUE_NO_TRAY` and `PALIQUE_NO_HUD` are for development only; in normal
  use the tray is provided by noctalia (or any StatusNotifierItem host).
- The Nemotron streaming backend needs the NeMo-Speech.cpp runtime installed by
  `install.sh` (or point `PALIQUE_NEMO_SDK` at a local install). The binary
  loads it with `dlopen`; `cargo test` and Whisper builds do not need it.
- After editing the config, restart the service with `palique service restart`.
- Streaming backend checks can use a temporary config/data/runtime tree with
  `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_RUNTIME_DIR`, `PALIQUE_NO_TRAY=1`,
  `PALIQUE_NO_HUD=1`, and fake `pw-record`/`wl-copy` scripts in `PATH`.

## Uninstallation

```bash
rm -f ~/.local/bin/palique
rm -rf ~/.config/palique ~/.local/share/palique
```

This also removes the NeMo-Speech.cpp runtime and the downloaded models.

And remove the blocks between `// >>> palique` and `// <<< palique` from
`~/.config/niri/cfg/keybinds.kdl` and `autostart.kdl` (or restore the `.bak` files).

## License

Palique is licensed under the [MIT License](LICENSE). Third-party components,
models, and tools are listed in
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
