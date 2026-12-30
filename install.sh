#!/usr/bin/env bash
# Palique installer. Everything happens in user space: it does not use sudo.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${HOME}/.local/bin"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/palique"
CONFIG_FILE="${CONFIG_DIR}/config.toml"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/palique"
MODELS_DIR="${DATA_DIR}/models"
NEMO_DIR="${DATA_DIR}/nemo-speech"
NEMO_VERSION="${PALIQUE_NEMO_VERSION:-0.3.1}"
STREAMING_MODEL="nemotron-3.5-asr-streaming-0.6b.q8_0.gguf"
STREAMING_MODEL_URL="https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b/resolve/main/${STREAMING_MODEL}"
NIRI_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/niri"
WITH_NIRI=1
MARK_START="// >>> palique"
MARK_END="// <<< palique"

usage() {
    cat <<'EOF'
Usage: ./install.sh [--no-niri]

Builds Palique in release mode (with CUDA if nvcc is available), installs the
binary at ~/.local/bin/palique, creates ~/.config/palique/config.toml if it does
not exist, and prepares ~/.local/share/palique/models.

It also installs the NeMo-Speech.cpp runtime and downloads the Nemotron 3.5
streaming model in user space for the optional streaming backend.

Without --no-niri, it also adds the shortcuts and autostart entry to the niri
configuration (~/.config/niri/cfg/keybinds.kdl and autostart.kdl) idempotently
and with a .bak backup. If niri validation fails, it restores the backup.

Optional variables:
  PALIQUE_CUDA=0            Build for CPU only (no CUDA)
  CMAKE_CUDA_ARCHITECTURES  CUDA architectures (defaults to your GPU's)
  PALIQUE_STREAMING=0       Skip the NeMo-Speech.cpp runtime and streaming model
  PALIQUE_NEMO_VERSION      NeMo-Speech.cpp release version (default: 0.3.1)

It never uses sudo.
EOF
}

for arg in "$@"; do
    case "$arg" in
        --no-niri) WITH_NIRI=0 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "install.sh: unknown option: $arg" >&2; usage >&2; exit 2 ;;
    esac
done

# ── 1. Build ─────────────────────────────────────────────────────────────────
cd "$REPO_DIR"
FEATURES=()
if [ "${PALIQUE_CUDA:-auto}" != "0" ] && command -v nvcc >/dev/null 2>&1; then
    FEATURES+=(--features cuda)
    if [ -z "${CMAKE_CUDA_ARCHITECTURES:-}" ] && command -v nvidia-smi >/dev/null 2>&1; then
        caps="$(nvidia-smi --query-gpu=compute_cap --format=csv,noheader 2>/dev/null | tr -d ' .' | paste -sd ';' - || true)"
        if [ -n "$caps" ]; then
            export CMAKE_CUDA_ARCHITECTURES="$caps"
        fi
    fi
fi
export WHISPER_DONT_GENERATE_BINDINGS="${WHISPER_DONT_GENERATE_BINDINGS:-1}"
echo "Building Palique${FEATURES:+ (with CUDA)}…"
cargo build --release "${FEATURES[@]}"

# ── 2. Install binary ────────────────────────────────────────────────────────
mkdir -p "$BIN_DIR"
install -m 0755 target/release/palique "$BIN_DIR/palique"
echo "Binary installed at $BIN_DIR/palique"
case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) echo "Warning: $BIN_DIR is not in your PATH; add it to use 'palique' and the shortcuts." ;;
esac

# ── 3. Default configuration (never overwrite an existing one) and models folder ─
mkdir -p "$CONFIG_DIR" "$MODELS_DIR"
if [ ! -e "$CONFIG_FILE" ]; then
    cat >"$CONFIG_FILE" <<'EOF'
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
EOF
    echo "Configuration created at $CONFIG_FILE"
else
    echo "Existing configuration kept: $CONFIG_FILE"
fi

# ── 3b. Streaming backend runtime and model (user space, no sudo) ────────────
install_nemo_sdk() {
    local arch backend identity marker archive url tmp expected actual
    case "$(uname -s)/$(uname -m)" in
        Linux/x86_64|Linux/amd64) arch=x86_64 ;;
        Linux/aarch64|Linux/arm64) arch=aarch64 ;;
        *)
            echo "Warning: NeMo-Speech.cpp prebuilt archives are not available for $(uname -s)/$(uname -m)." >&2
            return 1
            ;;
    esac
    backend=cpu
    if [ "${PALIQUE_CUDA:-auto}" != "0" ] && command -v nvidia-smi >/dev/null 2>&1 && [ "$arch" = x86_64 ]; then
        backend=cuda
    fi
    identity="${NEMO_VERSION} ${arch} ${backend}"
    marker="${NEMO_DIR}/.palique-sdk"
    if [ -f "${NEMO_DIR}/lib/libnemo_speech_asr_c.so" ] && [ -f "$marker" ] && [ "$(cat "$marker")" = "$identity" ]; then
        echo "NeMo-Speech.cpp ${NEMO_VERSION} (${backend}) already installed at ${NEMO_DIR}."
        return 0
    fi
    archive="nemo-speech-${NEMO_VERSION}-linux-${arch}-${backend}.tar.gz"
    url="https://github.com/NVIDIA/NeMo-Speech.cpp/releases/download/v${NEMO_VERSION}/${archive}"
    echo "Downloading NeMo-Speech.cpp ${NEMO_VERSION} (${backend})…"
    mkdir -p "${DATA_DIR}" || return 1
    tmp="$(mktemp -d "${DATA_DIR}/.nemo-speech.XXXXXX")" || return 1
    if ! curl --fail --location --silent --show-error --retry 3 \
        --output "${tmp}/${archive}" "$url"; then
        echo "Warning: could not download ${url}" >&2
        rm -rf "$tmp"
        return 1
    fi
    if ! curl --fail --location --silent --show-error --retry 3 \
        --output "${tmp}/${archive}.sha256" "${url}.sha256"; then
        echo "Warning: could not download the checksum for ${archive}" >&2
        rm -rf "$tmp"
        return 1
    fi
    expected="$(awk 'NR == 1 { print $1 }' "${tmp}/${archive}.sha256")"
    actual="$(sha256sum "${tmp}/${archive}" | awk '{ print $1 }')"
    if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then
        echo "Warning: checksum mismatch for ${archive}" >&2
        rm -rf "$tmp"
        return 1
    fi
    mkdir -p "${tmp}/extract" || { rm -rf "$tmp"; return 1; }
    if ! tar -xzf "${tmp}/${archive}" -C "${tmp}/extract" --strip-components=1; then
        echo "Warning: could not extract ${archive}" >&2
        rm -rf "$tmp"
        return 1
    fi
    if [ ! -e "${tmp}/extract/lib/libnemo_speech_asr_c.so" ]; then
        echo "Warning: ${archive} does not contain the expected ASR C API library." >&2
        rm -rf "$tmp"
        return 1
    fi
    rm -rf "$NEMO_DIR"
    if ! mv "${tmp}/extract" "$NEMO_DIR"; then
        echo "Warning: could not install NeMo-Speech.cpp at ${NEMO_DIR}" >&2
        rm -rf "$tmp"
        return 1
    fi
    printf '%s\n' "$identity" >"$NEMO_DIR/.palique-sdk"
    rm -rf "$tmp"
    echo "NeMo-Speech.cpp ${NEMO_VERSION} installed at ${NEMO_DIR}."
    return 0
}

download_streaming_model() {
    local model_path="${MODELS_DIR}/${STREAMING_MODEL}"
    if [ -s "$model_path" ]; then
        echo "Streaming model already present at ${model_path}."
        return 0
    fi
    mkdir -p "$MODELS_DIR" || return 1
    echo "Downloading streaming model ${STREAMING_MODEL} (~742 MB, one time)…"
    if ! curl --fail --location --silent --show-error --retry 3 --continue-at - \
        --output "${model_path}.part" "$STREAMING_MODEL_URL"; then
        echo "Warning: could not download ${STREAMING_MODEL_URL}" >&2
        [ -s "${model_path}.part" ] || rm -f "${model_path}.part"
        return 1
    fi
    if [ ! -s "${model_path}.part" ]; then
        rm -f "${model_path}.part"
        echo "Warning: the ${STREAMING_MODEL} download was empty" >&2
        return 1
    fi
    mv "${model_path}.part" "$model_path" || return 1
    echo "Streaming model ready at ${model_path}."
    return 0
}

if [ "${PALIQUE_STREAMING:-1}" != "0" ]; then
    if ! install_nemo_sdk; then
        echo "Warning: streaming backend runtime not installed; Whisper still works. Retry with ./install.sh later." >&2
    fi
    if ! download_streaming_model; then
        echo "Warning: streaming model not downloaded; run 'palique model download' with engine.backend = \"nemotron\" later." >&2
    fi
else
    echo "PALIQUE_STREAMING=0: skipping NeMo-Speech.cpp runtime and streaming model."
fi

# ── 4. niri integration (optional, idempotent, with backup) ──────────────────
insert_before_closing_brace() {
    # Inserts the block (file $2) before the last "}" line of file $1.
    local target="$1" blockfile="$2" tmp
    tmp="$(mktemp)"
    if ! awk -v bf="$blockfile" '
        BEGIN {
            while ((getline line < bf) > 0) block = block line "\n"
        }
        { lines[NR] = $0 }
        END {
            last = 0
            for (i = NR; i >= 1; i--) {
                if (lines[i] ~ /^}[[:space:]]*$/) { last = i; break }
            }
            if (last == 0) { exit 1 }
            for (i = 1; i < last; i++) print lines[i]
            printf "%s", block
            for (i = last; i <= NR; i++) print lines[i]
        }
    ' "$target" >"$tmp"; then
        rm -f "$tmp"
        return 1
    fi
    cat "$tmp" >"$target"
    rm -f "$tmp"
}

replace_block() {
    # Replaces the existing block between marker lines in file $1 with the block in $2.
    local target="$1" blockfile="$2" tmp
    tmp="$(mktemp)"
    if ! awk -v start="$MARK_START" -v end="$MARK_END" -v bf="$blockfile" '
        BEGIN {
            while ((getline line < bf) > 0) block = block line "\n"
        }
        index($0, start) && !done { printf "%s", block; skip = 1; next }
        skip && index($0, end) { skip = 0; done = 1; next }
        !skip { print }
    ' "$target" >"$tmp"; then
        rm -f "$tmp"
        return 1
    fi
    cat "$tmp" >"$target"
    rm -f "$tmp"
}

append_block() {
    local target="$1" blockfile="$2"
    if [ -s "$target" ] && [ "$(tail -c 1 "$target" | wc -l)" -eq 0 ]; then
        printf '\n' >>"$target"
    fi
    printf '\n' >>"$target"
    cat "$blockfile" >>"$target"
}

niri_dir_of() {
    # Returns the directory that contains $1 inside the niri config, or empty.
    local name="$1"
    if [ -f "$NIRI_DIR/cfg/$name" ]; then
        printf '%s' "$NIRI_DIR/cfg"
    elif [ -f "$NIRI_DIR/$name" ]; then
        printf '%s' "$NIRI_DIR"
    fi
}

if [ "$WITH_NIRI" -eq 0 ]; then
    echo "--no-niri: not touching the niri configuration."
    echo "When you want to apply it, run ./install.sh without --no-niri."
    exit 0
fi

CHANGED_FILES=()
BACKUP_FILES=()

backup_once() {
    local f="$1"
    if [ ! -e "$f.bak" ]; then
        cp -p "$f" "$f.bak"
    fi
    BACKUP_FILES+=("$f")
}

KEYBINDS_DIR="$(niri_dir_of keybinds.kdl || true)"
if [ -n "$KEYBINDS_DIR" ]; then
    KEYBINDS="$KEYBINDS_DIR/keybinds.kdl"
    blockfile="$(mktemp)"
    cat >"$blockfile" <<EOF
    $MARK_START
    Mod+D hotkey-overlay-title="Palique: dictate (cursor)" { spawn-sh "palique toggle --cursor"; }
    Mod+Shift+D hotkey-overlay-title="Palique: dictate (clipboard)" { spawn-sh "palique toggle --clipboard"; }
    $MARK_END
EOF
    if grep -qF "$MARK_START" "$KEYBINDS"; then
        current_block="$(mktemp)"
        awk -v start="$MARK_START" -v end="$MARK_END" '
            index($0, start) { in_block = 1 }
            in_block { print }
            in_block && index($0, end) { exit }
        ' "$KEYBINDS" >"$current_block"
        if cmp -s "$current_block" "$blockfile"; then
            echo "Palique shortcuts already up to date in $KEYBINDS (no changes)."
            rm -f "$current_block" "$blockfile"
        else
            rm -f "$current_block"
            backup_once "$KEYBINDS"
            replace_block "$KEYBINDS" "$blockfile"
            CHANGED_FILES+=("$KEYBINDS")
            echo "Palique shortcuts updated in $KEYBINDS (Mod+D cursor, Mod+Shift+D clipboard)."
            rm -f "$blockfile"
        fi
    else
        backup_once "$KEYBINDS"
        if insert_before_closing_brace "$KEYBINDS" "$blockfile"; then
            CHANGED_FILES+=("$KEYBINDS")
            echo "Shortcuts added to $KEYBINDS (Mod+D cursor, Mod+Shift+D clipboard)."
        else
            echo "Warning: no 'binds { … }' block found in $KEYBINDS; add manually:" >&2
            cat "$blockfile" >&2
        fi
        rm -f "$blockfile"
    fi
else
    echo "Warning: keybinds.kdl not found in $NIRI_DIR; add manually inside 'binds { … }':"
    echo '    Mod+D hotkey-overlay-title="Palique: dictate (cursor)" { spawn-sh "palique toggle --cursor"; }'
    echo '    Mod+Shift+D hotkey-overlay-title="Palique: dictate (clipboard)" { spawn-sh "palique toggle --clipboard"; }'
fi

AUTOSTART_DIR="$(niri_dir_of autostart.kdl || true)"
if [ -n "$AUTOSTART_DIR" ]; then
    AUTOSTART="$AUTOSTART_DIR/autostart.kdl"
    blockfile="$(mktemp)"
    cat >"$blockfile" <<EOF
$MARK_START
spawn-at-startup "palique" "service" "start"
$MARK_END
EOF
    if grep -qF "$MARK_START" "$AUTOSTART"; then
        current_block="$(mktemp)"
        awk -v start="$MARK_START" -v end="$MARK_END" '
            index($0, start) { in_block = 1 }
            in_block { print }
            in_block && index($0, end) { exit }
        ' "$AUTOSTART" >"$current_block"
        if cmp -s "$current_block" "$blockfile"; then
            echo "Palique autostart already up to date in $AUTOSTART (no changes)."
            rm -f "$current_block" "$blockfile"
        else
            rm -f "$current_block"
            backup_once "$AUTOSTART"
            replace_block "$AUTOSTART" "$blockfile"
            CHANGED_FILES+=("$AUTOSTART")
            echo "Palique autostart updated in $AUTOSTART."
            rm -f "$blockfile"
        fi
    else
        backup_once "$AUTOSTART"
        append_block "$AUTOSTART" "$blockfile"
        CHANGED_FILES+=("$AUTOSTART")
        echo "Autostart added to $AUTOSTART."
        rm -f "$blockfile"
    fi
else
    echo "Warning: autostart.kdl not found in $NIRI_DIR; add manually:"
    echo 'spawn-at-startup "palique" "service" "start"'
fi

# Validate the niri config if something changed and the tool is available.
if [ "${#CHANGED_FILES[@]}" -gt 0 ] && command -v niri >/dev/null 2>&1 && [ -f "$NIRI_DIR/config.kdl" ]; then
    if niri validate --config "$NIRI_DIR/config.kdl" >/dev/null 2>&1; then
        echo "niri configuration validated successfully."
    else
        echo "Error: niri validate failed; restoring backups." >&2
        for f in "${BACKUP_FILES[@]}"; do
            [ -e "$f.bak" ] && cp -p "$f.bak" "$f"
        done
        exit 1
    fi
fi

echo "Done. Next step: log in to niri again (or run 'palique service start')"
echo "and press Mod+D for your first dictation. Whisper is downloaded on first use if configured."
