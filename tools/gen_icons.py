#!/usr/bin/env python3
"""Generates Palique's tray icons and beeps.

Outputs:
  assets/icons/<state>_<size>.rgba  (raw uncompressed RGBA, for embedding in the binary)
  assets/icons/png/<state>_<size>.png (preview)
  assets/beep_start.wav, assets/beep_stop.wav
"""
from __future__ import annotations

import math
import struct
import wave
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ICONS_DIR = ROOT / "assets" / "icons"
PNG_DIR = ICONS_DIR / "png"

UNIT = 22.0  # logical icon grid
SS = 8  # supersampling

NEUTRAL = (194, 199, 208, 255)
RED = (229, 72, 77, 255)
AMBER = (245, 165, 36, 255)
GREEN = (48, 164, 108, 255)
WHITE = (255, 255, 255, 255)

SIZES = (22, 44)


def s(v: float, k: float) -> float:
    return v * k


def thick_line(draw: ImageDraw.ImageDraw, p0, p1, width_px: float, fill):
    """Line with rounded ends; p0/p1 and width_px are already in pixels."""
    x0, y0 = p0
    x1, y1 = p1
    draw.line([x0, y0, x1, y1], fill=fill, width=max(1, round(width_px)))
    r = width_px / 2.0
    draw.ellipse([x0 - r, y0 - r, x0 + r, y0 + r], fill=fill)
    draw.ellipse([x1 - r, y1 - r, x1 + r, y1 + r], fill=fill)


def draw_mic(draw: ImageDraw.ImageDraw, cx: float, cy: float, height: float, fill, k: float):
    """Classic microphone (capsule + U-shaped stand + foot) centered at (cx, cy) with `height` in units."""
    scale = height / 18.0

    def P(x: float, y: float):
        return ((cx + x * scale) * k, (cy + y * scale) * k)

    def R(x0: float, y0: float, x1: float, y1: float):
        a = P(x0, y0)
        b = P(x1, y1)
        return [min(a[0], b[0]), min(a[1], b[1]), max(a[0], b[0]), max(a[1], b[1])]

    # Capsule
    capsule = R(-3.3, -9.0, 3.3, 1.6)
    radius = 3.3 * scale * k
    draw.rounded_rectangle(capsule, radius=radius, fill=fill)

    # U-shaped stand (lower semicircle)
    arc_cx, arc_cy, arc_r = 0.0, -0.6, 5.9
    bbox = R(arc_cx - arc_r, arc_cy - arc_r, arc_cx + arc_r, arc_cy + arc_r)
    stroke = max(1, round(1.7 * scale * k))
    draw.arc(bbox, start=0, end=180, fill=fill, width=stroke)
    # Rounded arc caps
    end_r = 1.7 * scale * k / 2.0
    for ang in (0, 180):
        px = arc_cx + arc_r * math.cos(math.radians(ang))
        py = arc_cy + arc_r * math.sin(math.radians(ang))
        q = P(px, py)
        draw.ellipse([q[0] - end_r, q[1] - end_r, q[0] + end_r, q[1] + end_r], fill=fill)

    # Foot
    w = 1.7 * scale * k
    thick_line(draw, P(0, 5.3), P(0, 8.2), w, fill)
    thick_line(draw, P(-3.2, 8.3), P(3.2, 8.3), w, fill)


def draw_circle_bg(draw: ImageDraw.ImageDraw, color, k: float):
    r = 10.3
    bbox = [s(11 - r, k), s(11 - r, k), s(11 + r, k), s(11 + r, k)]
    draw.ellipse(bbox, fill=color)


def render(state: str, size: int) -> Image.Image:
    px = size * SS
    k = px / UNIT
    img = Image.new("RGBA", (px, px), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)

    if state == "idle":
        draw_mic(d, 11.0, 11.0, 19.0, NEUTRAL, k)
    elif state == "recording":
        draw_circle_bg(d, RED, k)
        draw_mic(d, 11.0, 11.0, 12.8, WHITE, k)
    elif state == "transcribing":
        draw_circle_bg(d, AMBER, k)
        for x in (6.2, 11.0, 15.8):
            r = 1.65
            d.ellipse([s(x - r, k), s(11 - r, k), s(x + r, k), s(11 + r, k)], fill=WHITE)
    elif state == "ready":
        draw_circle_bg(d, GREEN, k)
        thick_line(d, (s(6.2, k), s(11.4, k)), (s(9.6, k), s(14.8, k)), 2.4 * k, WHITE)
        thick_line(d, (s(9.6, k), s(14.8, k)), (s(15.8, k), s(7.8, k)), 2.4 * k, WHITE)
    elif state == "error":
        draw_circle_bg(d, RED, k)
        thick_line(d, (s(11.0, k), s(5.8, k)), (s(11.0, k), s(12.4, k)), 2.4 * k, WHITE)
        r = 1.55
        d.ellipse([s(11 - r, k), s(16.1 - r, k), s(11 + r, k), s(16.1 + r, k)], fill=WHITE)
    else:
        raise ValueError(state)

    return img.resize((size, size), Image.Resampling.LANCZOS)


def write_beep(path: Path, freq: float, ms: int = 80, rate: int = 16000, amp: float = 0.22):
    n = int(rate * ms / 1000)
    fade = int(rate * 0.006)
    frames = bytearray()
    for i in range(n):
        env = 1.0
        if i < fade:
            env = i / fade
        elif i > n - fade:
            env = (n - i) / fade
        val = int(32767 * amp * env * math.sin(2 * math.pi * freq * i / rate))
        frames += struct.pack("<h", val)
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(bytes(frames))


def main():
    PNG_DIR.mkdir(parents=True, exist_ok=True)
    for state in ("idle", "recording", "transcribing", "ready", "error"):
        for size in SIZES:
            img = render(state, size)
            img.save(PNG_DIR / f"{state}_{size}.png")
            (ICONS_DIR / f"{state}_{size}.rgba").write_bytes(img.tobytes())
    assets = ROOT / "assets"
    write_beep(assets / "beep_start.wav", 880.0)
    write_beep(assets / "beep_stop.wav", 587.0)
    print("icons and beeps generated in", assets)


if __name__ == "__main__":
    main()
