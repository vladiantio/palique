# Provenance

Vendored copy of the `tinyasr` Rust library.

- Upstream: <https://github.com/dkaraush/tinyasr>
- Commit: `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (2026-12-29)
- License: Apache-2.0 (see `LICENSE` in this directory)
- Copied files: `Cargo.toml`, `LICENSE`, `README.md`, and `src/**`

Local modifications to `Cargo.toml`: the `[profile.release]` section was
removed because Cargo ignores profiles in path dependencies (Palique's root
profile applies instead), and `[lints.rust] dead_code = "allow"` silences an
upstream dead-code warning on a private field (`code0`). Everything else is
unmodified upstream source.
