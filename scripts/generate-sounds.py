#!/usr/bin/env python3
"""Generate Aurora's open-source 48 kHz XDG Sound Themes (UF38).

Synthesizes warm, short, clean-harmonic glass/marimba/aurora-chord audio cues
in pure Python (48 kHz stereo PCM) and encodes them to OGG Vorbis via ffmpeg,
normalizing integrated loudness so every cue sits comfortably without clipping
or jarring volume jumps.

Produces three freedesktop Sound Theme trees under resources/assets/sounds/:
  - aurora/          Full default Aurora glass/marimba/chord family
  - aurora-minimal/  Restrained low-profile sine ticks for quiet workspaces
  - aurora-silent/   Explicit zero-sound theme per XDG Sound Theme spec
"""

from __future__ import annotations

import math
import os
import shutil
import struct
import subprocess
import tempfile
import wave
from pathlib import Path

SAMPLE_RATE = 48_000
MAX_PEAK = 0.70  # -3.1 dBFS ceiling to leave headroom when mixing 4 voices


def env_perc(t: float, attack: float, decay: float) -> float:
    if t < 0.0:
        return 0.0
    if t < attack:
        # Half-cosine attack eliminates onset clicks.
        return 0.5 - 0.5 * math.cos(math.pi * t / max(attack, 1e-6))
    return math.exp(-(t - attack) / max(decay, 1e-6))


def env_fade_out(i: int, total: int, fade_samples: int) -> float:
    rem = total - 1 - i
    if rem >= fade_samples:
        return 1.0
    return 0.5 - 0.5 * math.cos(math.pi * max(rem, 0) / max(fade_samples, 1))


def render_notes(
    duration: float,
    notes: list[tuple[float, float, float, float, float, float, list[tuple[float, float]]]],
    shimmer: float = 0.0,
) -> tuple[list[float], list[float]]:
    """Render additive glass/marimba notes into stereo float buffers.

    Each note tuple: (start_s, freq_hz, amp, attack_s, decay_s, pan[-1..1], harmonics)
    where harmonics is a list of (ratio, relative_amp).
    """
    total = int(duration * SAMPLE_RATE)
    left = [0.0] * total
    right = [0.0] * total
    two_pi = 2.0 * math.pi

    for start_s, freq, amp, attack, decay, pan, harmonics in notes:
        start_i = max(0, int(start_s * SAMPLE_RATE))
        # Equal-power stereo panning.
        angle = (pan + 1.0) * 0.25 * math.pi
        g_l = math.cos(angle)
        g_r = math.sin(angle)
        for i in range(start_i, total):
            t = (i - start_i) / SAMPLE_RATE
            e = env_perc(t, attack, decay)
            if e < 1e-5 and t > attack:
                break
            sample = 0.0
            for ratio, h_amp in harmonics:
                # Higher partials decay slightly faster for a warm acoustic feel.
                h_decay = math.exp(-t * (ratio - 1.0) * 3.2) if ratio > 1.0 else 1.0
                sample += h_amp * h_decay * math.sin(two_pi * freq * ratio * t)
            if shimmer > 0.0:
                mod = 1.0 + shimmer * math.sin(two_pi * 5.2 * t)
                sample *= mod
            v = sample * amp * e
            left[i] += v * g_l
            right[i] += v * g_r

    fade = min(total // 6, int(0.012 * SAMPLE_RATE))
    for i in range(total):
        f = env_fade_out(i, total, fade)
        left[i] *= f
        right[i] *= f
    return left, right


def render_soft_noise_burst(
    duration: float,
    start_s: float,
    attack: float,
    decay: float,
    amp: float,
    cutoff_hz: float,
    seed: int = 42,
) -> tuple[list[float], list[float]]:
    """Deterministic filtered airy noise for trash-move/empty and shutter cues."""
    total = int(duration * SAMPLE_RATE)
    left = [0.0] * total
    right = [0.0] * total
    # Simple 1-pole low-pass on deterministic LCG noise.
    rc = 1.0 / (2.0 * math.pi * cutoff_hz)
    dt = 1.0 / SAMPLE_RATE
    alpha = dt / (rc + dt)
    state_l = 0.0
    state_r = 0.0
    x = seed & 0xFFFFFFFF
    start_i = max(0, int(start_s * SAMPLE_RATE))
    for i in range(start_i, total):
        t = (i - start_i) / SAMPLE_RATE
        e = env_perc(t, attack, decay)
        if e < 1e-5 and t > attack:
            break
        x = (1664525 * x + 1013904223) & 0xFFFFFFFF
        nl = ((x >> 8) / 8388608.0) - 1.0
        x = (1664525 * x + 1013904223) & 0xFFFFFFFF
        nr = ((x >> 8) / 8388608.0) - 1.0
        state_l += alpha * (nl - state_l)
        state_r += alpha * (nr - state_r)
        left[i] += state_l * amp * e
        right[i] += state_r * amp * e
    return left, right


def mix_buffers(
    a: tuple[list[float], list[float]],
    b: tuple[list[float], list[float]],
) -> tuple[list[float], list[float]]:
    n = max(len(a[0]), len(b[0]))
    l = [0.0] * n
    r = [0.0] * n
    for i in range(len(a[0])):
        l[i] += a[0][i]
        r[i] += a[1][i]
    for i in range(len(b[0])):
        l[i] += b[0][i]
        r[i] += b[1][i]
    return l, r


def normalize(
    left: list[float],
    right: list[float],
    target_rms_db: float,
    max_peak: float = MAX_PEAK,
) -> tuple[list[float], list[float]]:
    """Normalize active RMS loudness (K-approx) while clamping peak safely."""
    energy = 0.0
    active = 0
    peak = 0.0
    for l_s, r_s in zip(left, right):
        p = max(abs(l_s), abs(r_s))
        if p > peak:
            peak = p
        if p > 1e-4:
            energy += 0.5 * (l_s * l_s + r_s * r_s)
            active += 1
    if peak < 1e-9 or active == 0:
        return left, right
    rms = math.sqrt(energy / active)
    target_rms = 10.0 ** (target_rms_db / 20.0)
    gain = target_rms / max(rms, 1e-9)
    if peak * gain > max_peak:
        gain = max_peak / peak
    return [s * gain for s in left], [s * gain for s in right]


def write_ogg(path: Path, left: list[float], right: list[float]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(suffix=".wav", delete=False) as tmp:
        wav_path = Path(tmp.name)
    try:
        with wave.open(str(wav_path), "wb") as wf:
            wf.setnchannels(2)
            wf.setsampwidth(2)
            wf.setframerate(SAMPLE_RATE)
            frames = bytearray(len(left) * 4)
            offset = 0
            for l_s, r_s in zip(left, right):
                li = max(-32767, min(32767, int(round(l_s * 32767.0))))
                ri = max(-32767, min(32767, int(round(r_s * 32767.0))))
                struct.pack_into("<hh", frames, offset, li, ri)
                offset += 4
            wf.writeframes(frames)
        subprocess.run(
            [
                "ffmpeg",
                "-y",
                "-loglevel",
                "error",
                "-i",
                str(wav_path),
                "-c:a",
                "libvorbis",
                "-q:a",
                "6",
                "-ar",
                str(SAMPLE_RATE),
                "-ac",
                "2",
                str(path),
            ],
            check=True,
        )
    finally:
        wav_path.unlink(missing_ok=True)


# Clean acoustic harmonic recipes (fundamental + warm glass/marimba overtones).
GLASS = [(1.0, 1.0), (2.0, 0.24), (3.0, 0.08), (4.0, 0.03)]
MARIMBA = [(1.0, 1.0), (2.0, 0.14), (3.98, 0.09)]
PURE = [(1.0, 1.0), (2.0, 0.06)]
CHORD = [(1.0, 1.0), (2.0, 0.22), (3.0, 0.07), (5.0, 0.02)]


def build_aurora_theme() -> dict[str, tuple[list[float], list[float]]]:
    sounds: dict[str, tuple[list[float], list[float]]] = {}

    # --- Lifecycle ---
    # Warm ascending Aurora Cmaj9 chord shimmer (1.35 s)
    sounds["desktop-login"] = normalize(
        *render_notes(
            1.35,
            [
                (0.00, 261.63, 0.45, 0.018, 0.55, -0.35, CHORD),  # C4
                (0.06, 392.00, 0.42, 0.016, 0.52, 0.20, CHORD),   # G4
                (0.13, 493.88, 0.36, 0.015, 0.48, -0.15, GLASS),  # B4
                (0.20, 587.33, 0.34, 0.014, 0.46, 0.30, GLASS),   # D5
                (0.28, 659.25, 0.38, 0.014, 0.52, 0.00, GLASS),   # E5
                (0.38, 1046.50, 0.16, 0.020, 0.44, 0.10, PURE),   # C6 halo
            ],
            shimmer=0.04,
        ),
        target_rms_db=-18.5,
    )

    # Gentle descending resolving cadence for shutdown/restart (0.70 s)
    sounds["desktop-logout"] = normalize(
        *render_notes(
            0.70,
            [
                (0.00, 659.25, 0.42, 0.012, 0.22, 0.20, GLASS),   # E5
                (0.09, 493.88, 0.38, 0.012, 0.22, -0.15, GLASS),  # B4
                (0.18, 392.00, 0.40, 0.014, 0.24, 0.10, CHORD),   # G4
                (0.27, 261.63, 0.48, 0.016, 0.26, 0.00, CHORD),   # C4
            ],
        ),
        target_rms_db=-19.0,
    )

    # Lock / unlock (crisp glass pair)
    sounds["screen-lock"] = normalize(
        *render_notes(
            0.19,
            [
                (0.00, 880.00, 0.45, 0.004, 0.045, 0.12, MARIMBA),
                (0.055, 659.25, 0.42, 0.004, 0.065, -0.12, MARIMBA),
            ],
        ),
        target_rms_db=-20.0,
    )
    sounds["screen-unlock"] = normalize(
        *render_notes(
            0.22,
            [
                (0.00, 659.25, 0.40, 0.004, 0.050, -0.12, GLASS),
                (0.055, 880.00, 0.46, 0.005, 0.080, 0.12, GLASS),
            ],
        ),
        target_rms_db=-19.5,
    )

    # --- Clicks & Micro-interactions (15-38 ms ultra-light tactile) ---
    sounds["button-pressed"] = normalize(
        *render_notes(
            0.026,
            [(0.0, 920.0, 0.55, 0.0015, 0.007, 0.0, MARIMBA)],
        ),
        target_rms_db=-24.0,
        max_peak=0.35,
    )
    sounds["button-toggle-on"] = normalize(
        *render_notes(
            0.034,
            [
                (0.000, 740.0, 0.42, 0.0015, 0.008, -0.05, MARIMBA),
                (0.011, 1046.5, 0.50, 0.0015, 0.011, 0.05, GLASS),
            ],
        ),
        target_rms_db=-23.0,
        max_peak=0.38,
    )
    sounds["button-toggle-off"] = normalize(
        *render_notes(
            0.030,
            [
                (0.000, 987.77, 0.42, 0.0015, 0.008, 0.05, MARIMBA),
                (0.010, 698.46, 0.46, 0.0015, 0.010, -0.05, MARIMBA),
            ],
        ),
        target_rms_db=-23.5,
        max_peak=0.36,
    )
    sounds["tab-switch"] = normalize(
        *render_notes(
            0.024,
            [(0.0, 1180.0, 0.45, 0.0015, 0.0065, 0.0, PURE)],
        ),
        target_rms_db=-25.0,
        max_peak=0.32,
    )
    sounds["menu-popup"] = normalize(
        *render_notes(
            0.040,
            [
                (0.000, 620.0, 0.36, 0.002, 0.012, -0.08, PURE),
                (0.012, 840.0, 0.42, 0.002, 0.014, 0.08, GLASS),
            ],
        ),
        target_rms_db=-24.0,
        max_peak=0.35,
    )
    sounds["menu-popdown"] = normalize(
        *render_notes(
            0.032,
            [
                (0.000, 780.0, 0.36, 0.002, 0.010, 0.06, PURE),
                (0.009, 560.0, 0.38, 0.002, 0.011, -0.06, PURE),
            ],
        ),
        target_rms_db=-24.5,
        max_peak=0.33,
    )

    # Classic clean rounded single-pop volume OSD feedback
    sounds["audio-volume-change"] = normalize(
        *render_notes(
            0.060,
            [(0.0, 587.33, 0.65, 0.0025, 0.019, 0.0, MARIMBA)],
        ),
        target_rms_db=-18.5,
        max_peak=0.58,
    )

    # Soft warm low double-thud for invalid action / wrong password / sandbox block
    sounds["dialog-error"] = normalize(
        *render_notes(
            0.16,
            [
                (0.00, 220.0, 0.55, 0.004, 0.040, -0.06, MARIMBA),
                (0.055, 185.0, 0.58, 0.004, 0.055, 0.06, MARIMBA),
            ],
        ),
        target_rms_db=-19.0,
        max_peak=0.55,
    )

    # --- Notifications & AI Approval ---
    sounds["message-new-instant"] = normalize(
        *render_notes(
            0.24,
            [
                (0.00, 659.25, 0.44, 0.005, 0.075, -0.15, GLASS),
                (0.075, 987.77, 0.48, 0.005, 0.110, 0.15, GLASS),
            ],
        ),
        target_rms_db=-18.5,
    )
    sounds["dialog-warning"] = normalize(
        *render_notes(
            0.34,
            [
                (0.00, 783.99, 0.46, 0.005, 0.070, -0.18, GLASS),
                (0.085, 987.77, 0.48, 0.005, 0.075, 0.00, GLASS),
                (0.175, 1174.66, 0.50, 0.005, 0.115, 0.18, GLASS),
            ],
        ),
        target_rms_db=-17.5,
    )
    sounds["ai-approval"] = normalize(
        *render_notes(
            0.30,
            [
                (0.00, 587.33, 0.40, 0.006, 0.095, -0.22, GLASS),  # D5
                (0.065, 880.00, 0.44, 0.006, 0.105, 0.00, GLASS),  # A5
                (0.135, 1318.51, 0.42, 0.007, 0.125, 0.22, PURE),  # E6
            ],
            shimmer=0.05,
        ),
        target_rms_db=-18.0,
    )

    # --- System & Peripheral Events ---
    # Move to trash: soft papery drop + muted low tap
    sounds["trash-move"] = normalize(
        *mix_buffers(
            render_notes(
                0.115,
                [
                    (0.00, 420.0, 0.36, 0.003, 0.028, 0.0, MARIMBA),
                    (0.032, 310.0, 0.34, 0.003, 0.035, 0.0, MARIMBA),
                ],
            ),
            render_soft_noise_burst(0.115, 0.0, 0.004, 0.026, 0.22, 1800.0, seed=101),
        ),
        target_rms_db=-20.5,
    )
    # Empty trash: gentle airy sweep + light resolving chime
    sounds["trash-empty"] = normalize(
        *mix_buffers(
            render_soft_noise_burst(0.26, 0.0, 0.015, 0.085, 0.34, 2400.0, seed=202),
            render_notes(
                0.26,
                [
                    (0.07, 523.25, 0.26, 0.006, 0.065, -0.10, GLASS),
                    (0.13, 659.25, 0.28, 0.006, 0.080, 0.10, GLASS),
                ],
            ),
        ),
        target_rms_db=-19.5,
    )
    # Camera shutter: crisp clean dual click
    sounds["camera-shutter"] = normalize(
        *mix_buffers(
            render_soft_noise_burst(0.095, 0.000, 0.001, 0.009, 0.55, 4200.0, seed=303),
            mix_buffers(
                render_soft_noise_burst(0.095, 0.028, 0.001, 0.012, 0.42, 3200.0, seed=404),
                render_notes(
                    0.095,
                    [
                        (0.000, 1480.0, 0.35, 0.001, 0.006, 0.0, MARIMBA),
                        (0.028, 1120.0, 0.30, 0.001, 0.008, 0.0, MARIMBA),
                    ],
                ),
            ),
        ),
        target_rms_db=-18.5,
    )
    # Device added / removed (USB / Bluetooth)
    sounds["device-added"] = normalize(
        *render_notes(
            0.18,
            [
                (0.00, 523.25, 0.42, 0.004, 0.055, -0.12, GLASS),
                (0.065, 783.99, 0.46, 0.004, 0.075, 0.12, GLASS),
            ],
        ),
        target_rms_db=-19.5,
    )
    sounds["device-removed"] = normalize(
        *render_notes(
            0.16,
            [
                (0.00, 659.25, 0.42, 0.004, 0.050, 0.12, MARIMBA),
                (0.060, 440.00, 0.40, 0.004, 0.065, -0.12, MARIMBA),
            ],
        ),
        target_rms_db=-20.0,
    )
    # Power plug / low battery
    sounds["power-plug"] = normalize(
        *render_notes(
            0.20,
            [
                (0.00, 440.00, 0.40, 0.005, 0.055, -0.10, GLASS),
                (0.060, 554.37, 0.42, 0.005, 0.065, 0.00, GLASS),
                (0.115, 659.25, 0.44, 0.005, 0.075, 0.10, GLASS),
            ],
        ),
        target_rms_db=-19.0,
    )
    sounds["battery-low"] = normalize(
        *render_notes(
            0.28,
            [
                (0.00, 493.88, 0.46, 0.006, 0.065, 0.0, MARIMBA),
                (0.11, 392.00, 0.48, 0.006, 0.095, 0.0, MARIMBA),
            ],
        ),
        target_rms_db=-18.5,
    )

    # --- Optional Rich Animation Sound ---
    sounds["window-slide"] = normalize(
        *mix_buffers(
            render_soft_noise_burst(0.068, 0.0, 0.008, 0.022, 0.18, 1200.0, seed=505),
            render_notes(
                0.068,
                [(0.004, 520.0, 0.24, 0.005, 0.020, 0.0, PURE)],
            ),
        ),
        target_rms_db=-26.0,
        max_peak=0.25,
    )
    return sounds


def build_minimal_theme() -> dict[str, tuple[list[float], list[float]]]:
    """Minimal theme: ultra-restrained pure-sine cues for quiet workflows."""
    sounds: dict[str, tuple[list[float], list[float]]] = {}
    sounds["desktop-login"] = normalize(
        *render_notes(
            0.65,
            [
                (0.00, 392.00, 0.34, 0.015, 0.22, -0.10, PURE),
                (0.12, 587.33, 0.36, 0.015, 0.28, 0.10, PURE),
            ],
        ),
        target_rms_db=-22.0,
    )
    sounds["desktop-logout"] = normalize(
        *render_notes(
            0.45,
            [
                (0.00, 523.25, 0.32, 0.012, 0.16, 0.08, PURE),
                (0.11, 349.23, 0.34, 0.012, 0.20, -0.08, PURE),
            ],
        ),
        target_rms_db=-22.5,
    )
    sounds["screen-lock"] = normalize(
        *render_notes(0.09, [(0.0, 740.0, 0.35, 0.002, 0.028, 0.0, PURE)]),
        target_rms_db=-24.0,
    )
    sounds["screen-unlock"] = normalize(
        *render_notes(0.10, [(0.0, 880.0, 0.35, 0.002, 0.032, 0.0, PURE)]),
        target_rms_db=-24.0,
    )
    sounds["button-pressed"] = normalize(
        *render_notes(0.018, [(0.0, 1000.0, 0.30, 0.001, 0.0045, 0.0, PURE)]),
        target_rms_db=-28.0,
        max_peak=0.20,
    )
    sounds["button-toggle-on"] = normalize(
        *render_notes(0.022, [(0.0, 1100.0, 0.32, 0.001, 0.006, 0.0, PURE)]),
        target_rms_db=-27.0,
        max_peak=0.22,
    )
    sounds["button-toggle-off"] = normalize(
        *render_notes(0.020, [(0.0, 820.0, 0.30, 0.001, 0.0055, 0.0, PURE)]),
        target_rms_db=-27.5,
        max_peak=0.20,
    )
    sounds["tab-switch"] = normalize(
        *render_notes(0.016, [(0.0, 1240.0, 0.26, 0.001, 0.004, 0.0, PURE)]),
        target_rms_db=-29.0,
        max_peak=0.18,
    )
    sounds["menu-popup"] = normalize(
        *render_notes(0.022, [(0.0, 920.0, 0.28, 0.0015, 0.006, 0.0, PURE)]),
        target_rms_db=-28.0,
        max_peak=0.20,
    )
    sounds["menu-popdown"] = normalize(
        *render_notes(0.020, [(0.0, 720.0, 0.26, 0.0015, 0.0055, 0.0, PURE)]),
        target_rms_db=-28.5,
        max_peak=0.18,
    )
    sounds["audio-volume-change"] = normalize(
        *render_notes(0.045, [(0.0, 587.33, 0.45, 0.002, 0.014, 0.0, PURE)]),
        target_rms_db=-21.0,
        max_peak=0.45,
    )
    sounds["dialog-error"] = normalize(
        *render_notes(0.11, [(0.0, 210.0, 0.42, 0.004, 0.038, 0.0, PURE)]),
        target_rms_db=-22.0,
    )
    sounds["message-new-instant"] = normalize(
        *render_notes(0.14, [(0.0, 783.99, 0.36, 0.004, 0.055, 0.0, PURE)]),
        target_rms_db=-22.0,
    )
    sounds["dialog-warning"] = normalize(
        *render_notes(
            0.22,
            [
                (0.00, 783.99, 0.38, 0.004, 0.050, 0.0, PURE),
                (0.08, 1046.50, 0.40, 0.004, 0.065, 0.0, PURE),
            ],
        ),
        target_rms_db=-20.5,
    )
    sounds["ai-approval"] = normalize(
        *render_notes(
            0.20,
            [
                (0.00, 659.25, 0.36, 0.004, 0.055, 0.0, PURE),
                (0.07, 987.77, 0.38, 0.004, 0.070, 0.0, PURE),
            ],
        ),
        target_rms_db=-21.0,
    )
    sounds["trash-move"] = normalize(
        *render_notes(0.06, [(0.0, 360.0, 0.32, 0.002, 0.020, 0.0, PURE)]),
        target_rms_db=-24.0,
    )
    sounds["trash-empty"] = normalize(
        *render_notes(0.11, [(0.0, 480.0, 0.32, 0.003, 0.036, 0.0, PURE)]),
        target_rms_db=-23.5,
    )
    sounds["camera-shutter"] = normalize(
        *render_soft_noise_burst(0.055, 0.0, 0.001, 0.008, 0.38, 3600.0, seed=606),
        target_rms_db=-22.0,
    )
    sounds["device-added"] = normalize(
        *render_notes(0.11, [(0.0, 659.25, 0.34, 0.003, 0.040, 0.0, PURE)]),
        target_rms_db=-23.0,
    )
    sounds["device-removed"] = normalize(
        *render_notes(0.10, [(0.0, 440.00, 0.32, 0.003, 0.036, 0.0, PURE)]),
        target_rms_db=-23.5,
    )
    sounds["power-plug"] = normalize(
        *render_notes(0.12, [(0.0, 523.25, 0.34, 0.003, 0.042, 0.0, PURE)]),
        target_rms_db=-23.0,
    )
    sounds["battery-low"] = normalize(
        *render_notes(0.16, [(0.0, 392.00, 0.38, 0.004, 0.055, 0.0, PURE)]),
        target_rms_db=-21.5,
    )
    sounds["window-slide"] = normalize(
        *render_notes(0.030, [(0.0, 520.0, 0.18, 0.004, 0.010, 0.0, PURE)]),
        target_rms_db=-30.0,
        max_peak=0.14,
    )
    return sounds


def write_theme_index(dir_path: Path, name: str, comment: str, has_stereo: bool) -> None:
    dir_path.mkdir(parents=True, exist_ok=True)
    if has_stereo:
        body = (
            "[Sound Theme]\n"
            f"Name={name}\n"
            f"Comment={comment}\n"
            "Directories=stereo\n"
            "\n"
            "[stereo]\n"
            "OutputProfile=stereo\n"
        )
    else:
        body = (
            "[Sound Theme]\n"
            f"Name={name}\n"
            f"Comment={comment}\n"
            "Directories=\n"
        )
    (dir_path / "index.theme").write_text(body, encoding="utf-8", newline="\n")


def main() -> None:
    if shutil.which("ffmpeg") is None:
        raise SystemExit("ffmpeg is required to encode OGG Vorbis assets")

    repo = Path(__file__).resolve().parent.parent
    root = repo / "resources" / "assets" / "sounds"
    if root.exists():
        shutil.rmtree(root)

    aurora_dir = root / "aurora"
    write_theme_index(
        aurora_dir,
        "Aurora",
        "Aurora Desktop warm glass and marimba sound theme",
        has_stereo=True,
    )
    aurora_sounds = build_aurora_theme()
    for name, (l, r) in sorted(aurora_sounds.items()):
        write_ogg(aurora_dir / "stereo" / f"{name}.ogg", l, r)

    minimal_dir = root / "aurora-minimal"
    write_theme_index(
        minimal_dir,
        "Aurora Minimal",
        "Aurora Desktop restrained minimal sound theme",
        has_stereo=True,
    )
    minimal_sounds = build_minimal_theme()
    for name, (l, r) in sorted(minimal_sounds.items()):
        write_ogg(minimal_dir / "stereo" / f"{name}.ogg", l, r)

    silent_dir = root / "aurora-silent"
    write_theme_index(
        silent_dir,
        "Aurora Silent",
        "Aurora Desktop silent sound theme",
        has_stereo=False,
    )

    print(
        f"Generated {len(aurora_sounds)} aurora + {len(minimal_sounds)} minimal OGG assets "
        f"and silent theme under {root}"
    )


if __name__ == "__main__":
    main()
