# Per-backend configuration layout

Palique's backend options were spread across generic tables: `[model]` mixed
Whisper-only settings (`name`, `device`) with `idle_unload_secs` (shared by all
engines), `[streaming]` configured only Nemotron despite its generic name, and
`[tinyasr]` served both TinyASR variants. Once Nemotron and the two TinyASR
backends existed, it was no longer clear from the file which keys belonged to
which engine.

Backend options are grouped into flat top-level sections named after each
backend: `[whisper]` (`model`), `[nemotron]` (`model`, `chunk_ms`,
`endpoint_ms`), and `[tinyasr]` (`beam`, `threads`, `low_cpu`, `hotwords`).
`[engine]` keeps the backend selector (`backend`: `whisper`, `nemotron`,
`tinyasr`, or `tinyasr-stream`) and the shared model lifecycle:
`idle_unload_secs` and `device` (`auto`/`cuda`/`cpu`, used by Whisper and
Nemotron and ignored by TinyASR). `language` and `trailing_space` stay global,
as do `[audio]`, `[delivery]`, and `[hud]`. Both TinyASR variants keep sharing
one `[tinyasr]` section because they share the same model and options; only
`low_cpu` is streaming-specific.

Existing configurations in the old layout are migrated automatically when
loaded. Legacy `[model]` values are mapped to `[whisper]` (`name` → `model`) and
`[engine]` (`idle_unload_secs`, `device`), and `[streaming]` is mapped to
`[nemotron]`; values already present in the new sections win. The file is then
rewritten with the canonical commented template while preserving the values.
Before overwriting, the original is saved as `config.toml.bak`; the migrated
configuration is validated first, and an invalid or unwritable migration leaves
the original file untouched and returns an error. The rewrite uses a temporary
file renamed into place. Validation still checks every backend section even when
inactive, except the TinyASR language-compatibility check, which only applies
when a TinyASR backend is active.

`DEFAULT_CONFIG_TOML` in `src/config.rs` and the heredoc in `install.sh` keep
the same canonical template. `patch_engine_backend` still edits
`[engine] backend` in place when switching engines from the tray.
