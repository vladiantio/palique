#!/usr/bin/env python3
"""Generates THIRD_PARTY_LICENSES.md from Cargo.lock and local sources.

The dependency table is built from `cargo metadata --locked` (every external
package resolved in Cargo.lock), with copyright notices extracted from the
license files of the crate sources in the local Cargo registry. Vendored code
from `vendor/` and `protocols/` is listed separately; canonical license texts
live in `tools/licenses/`.
"""
from __future__ import annotations

import json
import re
import subprocess
import textwrap
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD_PARTY_LICENSES.md"
LICENSES_DIR = Path(__file__).resolve().parent / "licenses"

# (id, title, file in tools/licenses/, intro before the full text)
APPENDICES = [
    ("MIT", "MIT License", "MIT.txt", ""),
    ("Apache-2.0", "Apache License 2.0", "Apache-2.0.txt", ""),
    (
        "LLVM-exception",
        "Apache License 2.0 with LLVM Exceptions",
        "LLVM-exception.txt",
        "The Apache License 2.0 applies, with the following exception:\n\n",
    ),
    ("BSD-3-Clause", "BSD 3-Clause License", "BSD-3-Clause.txt", ""),
    ("ISC", "ISC License", "ISC.txt", ""),
    ("Unlicense", "The Unlicense", "Unlicense.txt", ""),
    ("0BSD", "Zero-Clause BSD", "0BSD.txt", ""),
    ("Zlib", "zlib License", "Zlib.txt", ""),
    ("Unicode-3.0", "Unicode License v3", "Unicode-3.0.txt", ""),
    (
        "LGPL-2.1-or-later",
        "GNU Lesser General Public License 2.1 or later",
        "LGPL-2.1-or-later.txt",
        "",
    ),
    (
        "OpenMDW-1.1",
        "OpenMDW License Agreement 1.1",
        "OpenMDW-1.1.txt",
        "",
    ),
]

# License identifiers referenced by the runtime-downloaded components.
RUNTIME_LICENSE_IDS = {"MIT", "Apache-2.0", "OpenMDW-1.1"}

LICENSE_FILE_RE = re.compile(
    r"(?i)^(?:licen[cs]e|copying|notice|unlicense)(?:$|[.\-_])"
)


def cargo_packages() -> list[dict]:
    output = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=ROOT,
        text=True,
    )
    metadata = json.loads(output)
    return [p for p in metadata["packages"] if p.get("source") is not None]


def normalize_notice(text: str) -> str:
    text = text.lower().replace("(c)", "").replace("©", "")
    return re.sub(r"[^a-z0-9]+", "", text)


def crate_copyright(manifest_path: str) -> list[str]:
    root = Path(manifest_path).parent
    try:
        entries = sorted(root.iterdir())
    except OSError:
        return []
    found: dict[str, str] = {}
    for path in entries:
        if not path.is_file() or not LICENSE_FILE_RE.match(path.name):
            continue
        try:
            content = path.read_text(encoding="utf-8", errors="ignore")
        except OSError:
            continue
        for line in content.splitlines():
            line = re.sub(r"\s+", " ", line).strip()
            if not line.startswith("Copyright"):
                continue
            if "[yyyy]" in line or "name of copyright owner" in line:
                continue
            key = normalize_notice(line)
            if not key:
                continue
            previous = found.get(key)
            if previous is None or (
                ("(c)" in line or "©" in line)
                and not ("(c)" in previous or "©" in previous)
            ):
                found[key] = line
    return list(found.values())


def used_license_ids(packages: list[dict]) -> set[str]:
    used = set(RUNTIME_LICENSE_IDS)
    for package in packages:
        expression = package.get("license") or ""
        for token in re.findall(r"[A-Za-z0-9.+-]+", expression):
            if token in {"OR", "AND", "WITH"}:
                continue
            used.add(token)
    return used


def xml_copyright(path: Path) -> str:
    text = path.read_text(encoding="utf-8")
    match = re.search(r"<copyright>(.*?)</copyright>", text, re.S)
    if not match:
        raise SystemExit(f"no <copyright> block in {path.relative_to(ROOT)}")
    return textwrap.dedent(match.group(1)).strip()


def table_cell(text: str) -> str:
    return text.replace("|", "\\|").replace("<", "&lt;").replace(">", "&gt;")


def paragraph(text: str) -> str:
    return textwrap.fill(
        text, width=80, break_long_words=False, break_on_hyphens=False
    )


def bullet(text: str) -> str:
    return textwrap.fill(
        text,
        width=80,
        subsequent_indent="  ",
        break_long_words=False,
        break_on_hyphens=False,
    )


def main() -> None:
    packages = sorted(cargo_packages(), key=lambda p: (p["name"].lower(), p["version"]))
    used = used_license_ids(packages)
    appendices = []
    letter = ord("A")
    refs: dict[str, str] = {}
    for license_id, title, filename, intro in APPENDICES:
        if license_id not in used:
            continue
        label = chr(letter)
        letter += 1
        refs[license_id] = f"Appendix {label}"
        appendices.append((label, license_id, title, filename, intro))
    unknown = sorted(used - {license_id for _, license_id, *_ in appendices})
    if unknown:
        raise SystemExit(f"no license text configured for: {', '.join(unknown)}")

    lines: list[str] = []
    lines.append("<!-- Generated by tools/gen_third_party_licenses.py; do not edit by hand. -->")
    lines.append("")
    lines.append("# Third-Party Licenses")
    lines.append("")
    lines.append(
        paragraph(
            "Palique is licensed under the MIT License (see [`LICENSE`](LICENSE)). This "
            "file lists the third-party components, models, and tools used by Palique "
            "and the license texts that apply to them."
        )
    )
    lines.append("")
    lines.append("## Included in the repository or binary")
    lines.append("")
    lines.append("### Vendored: TinyASR")
    lines.append("")
    lines.append("- Location: `vendor/tinyasr/`")
    lines.append(
        "- Upstream: <https://github.com/dkaraush/tinyasr> "
        "(commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`)"
    )
    lines.append(f"- License: Apache-2.0 ({refs.get('Apache-2.0', 'Apache-2.0')})")
    lines.append("")
    lines.append("### Statically linked: whisper.cpp and ggml")
    lines.append("")
    lines.append(
        paragraph(
            "`whisper-rs-sys` 0.15.0 bundles whisper.cpp and ggml in its crate source and "
            "compiles them into the Palique binary."
        )
    )
    lines.append("")
    lines.append("- Upstream: <https://github.com/ggml-org/whisper.cpp>")
    lines.append("- Copyright: Copyright (c) 2023-2024 The ggml authors")
    lines.append(f"- License: MIT ({refs.get('MIT', 'MIT')})")
    lines.append("")
    lines.append("### Embedded: Wayland protocol definitions")
    lines.append("")
    lines.append(
        paragraph(
            "The XML protocol definitions in `protocols/` are embedded into the binary "
            "via `wayland-scanner`. Their copyright and permission notices are "
            "reproduced below."
        )
    )
    for xml in sorted((ROOT / "protocols").glob("*.xml")):
        relative = xml.relative_to(ROOT).as_posix()
        lines.append("")
        lines.append(f"#### `{relative}`")
        lines.append("")
        lines.append("```text")
        lines.append(xml_copyright(xml))
        lines.append("```")
    lines.append("")
    lines.append("### Rust crates")
    lines.append("")
    lines.append(
        paragraph(
            "Every external package resolved in `Cargo.lock`, including transitive and "
            "build dependencies. Crate names link to their upstream repository; "
            "copyright notices are extracted from each crate's license files. Where a "
            "crate ships no notice (`—`), the upstream repository holds the "
            "authoritative notice."
        )
    )
    lines.append("")
    lines.append("| Crate | Version | License | Copyright notice |")
    lines.append("| --- | --- | --- | --- |")
    for package in packages:
        name = package["name"]
        version = package["version"]
        license_expr = package.get("license") or "Unknown"
        url = package.get("repository") or f"https://crates.io/crates/{name}"
        notices = crate_copyright(package["manifest_path"])
        notice = "<br>".join(table_cell(n) for n in notices) if notices else "—"
        lines.append(
            f"| [{name}]({url}) | {version} | {table_cell(license_expr)} | {notice} |"
        )
    lines.append("")
    lines.append("## Downloaded at runtime (not distributed with Palique)")
    lines.append("")
    lines.append(
        paragraph(
            "Palique downloads these components into the user's XDG data directory on "
            "first use or during `install.sh`. They are not part of the Palique "
            "repository or binary; the licenses below apply to the downloaded "
            "components."
        )
    )
    lines.append("")
    lines.append(
        bullet(
            "- **Whisper ggml models** (`ggml-*.bin`): from "
            "[ggerganov/whisper.cpp](https://huggingface.co/ggerganov/whisper.cpp) on "
            f"Hugging Face. License: MIT ({refs['MIT']})."
        )
    )
    lines.append(
        bullet(
            "- **Nemotron 3.5 ASR Streaming 0.6B** "
            "(`nemotron-3.5-asr-streaming-0.6b.q8_0.gguf`): from "
            "[nvidia/nemotron-3.5-asr-streaming-0.6b]"
            "(https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b) on Hugging "
            f"Face. License: OpenMDW-1.1 ({refs['OpenMDW-1.1']})."
        )
    )
    lines.append(
        bullet(
            "- **TinyASR language models** (`*.tzf`): from "
            "[TelegramMessenger/TinyASR](https://huggingface.co/TelegramMessenger/TinyASR) "
            f"on Hugging Face. License: Apache-2.0 ({refs['Apache-2.0']})."
        )
    )
    lines.append(
        bullet(
            "- **Silero VAD** (`silero_vad.onnx`): from "
            "[snakers4/silero-vad](https://github.com/snakers4/silero-vad), distributed by "
            f"the TinyASR model repository. License: MIT ({refs['MIT']})."
        )
    )
    lines.append(
        bullet(
            "- **NeMo-Speech.cpp 0.3.1** (streaming runtime, loaded with `dlopen`): from "
            "[NVIDIA/NeMo-Speech.cpp](https://github.com/NVIDIA/NeMo-Speech.cpp) release "
            "`v0.3.1`. Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights "
            f"reserved. License: Apache-2.0 ({refs['Apache-2.0']}). The installed "
            "archive includes its own `share/licenses/nemo-speech/` with `LICENSE`, "
            "`NOTICE`, and `THIRD_PARTY_NOTICES.md` (covering ggml, llama.cpp, "
            "cpp-httplib, miniaudio, protobuf, and re2)."
        )
    )
    lines.append("")
    lines.append("## External system tools")
    lines.append("")
    lines.append(
        paragraph(
            "Palique invokes these tools as separate processes; they are not bundled or "
            "linked and are installed by the system package manager. Their own "
            "licenses apply:"
        )
    )
    lines.append("")
    lines.append("| Tool | Used for | Project | License |")
    lines.append("| --- | --- | --- | --- |")
    lines.append(
        "| `pw-record`, `pw-play` | Audio capture and beeps | "
        "[PipeWire](https://gitlab.freedesktop.org/pipewire/pipewire) | MIT |"
    )
    lines.append(
        "| `wl-copy` | Clipboard delivery | "
        "[wl-clipboard](https://github.com/bugaevc/wl-clipboard) | GPL-3.0-or-later |"
    )
    lines.append(
        "| `notify-send` | Desktop notifications | "
        "[libnotify](https://gitlab.gnome.org/GNOME/libnotify) | LGPL-2.1-or-later |"
    )
    lines.append(
        "| `curl` | Model and runtime downloads | [curl](https://curl.se/) | curl license |"
    )
    lines.append(
        "| `tar`, `gzip` | Extracting the NeMo-Speech.cpp archive (`install.sh`) | "
        "[GNU tar](https://www.gnu.org/software/tar/), "
        "[gzip](https://www.gnu.org/software/gzip/) | GPL-3.0-or-later |"
    )
    lines.append("")
    lines.append("## License texts")
    for label, license_id, title, filename, intro in appendices:
        text = (LICENSES_DIR / filename).read_text(encoding="utf-8").rstrip("\n")
        lines.append("")
        lines.append(f"### Appendix {label}: {title}")
        lines.append("")
        if intro:
            lines.append(intro.rstrip("\n"))
            lines.append("")
        lines.append("```text")
        lines.append(text)
        lines.append("```")
    lines.append("")

    OUT.write_text("\n".join(lines), encoding="utf-8")
    print(f"wrote {OUT.relative_to(ROOT)} ({len(packages)} crates, {len(appendices)} appendices)")


if __name__ == "__main__":
    main()
