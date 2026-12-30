#!/usr/bin/env python3
"""Check docs/design/tokens.json: every theme defines every role, and every
text/background pair in use meets WCAG contrast.

Usage: python3 tools/check_tokens.py [--table]
Exits 1 when a pair is below its minimum. Needs no third-party packages.
"""
import json
import pathlib
import sys

TOKENS = pathlib.Path(__file__).resolve().parent.parent / "docs/design/tokens.json"

BODY = ["ground", "surface", "surface_muted", "hover", "selected"]
SYNTAX = ["syntax_keyword", "syntax_string", "syntax_number", "syntax_comment",
          "syntax_function", "syntax_type"]

# (foreground, backgrounds, minimum ratio)
PAIRS = [
    ("text", BODY + ["accent_soft", "indigo_soft", "selection"], 4.5),
    ("text_secondary", BODY + ["accent_soft", "notice_soft", "selection"], 4.5),
    ("text_muted", BODY, 4.5),
    ("accent", ["ground", "surface", "surface_muted"], 4.5),
    # On accent_soft the accent is used for icons and the unsaved dot only.
    ("accent", ["accent_soft"], 3.0),
    ("indigo", ["ground", "surface", "surface_muted", "indigo_soft", "selection"], 4.5),
    ("on_accent", ["accent_fill"], 4.5),
    ("notice", ["notice_soft", "surface"], 4.5),
    ("match_text", ["match_ground"], 4.5),
    ("match_current_text", ["match_current_ground"], 4.5),
    # Non-text: a selection must stand out from the text around it, and the
    # current match from the others.
    ("selection", ["surface"], 1.5),
    ("match_current_ground", ["match_ground"], 1.5),
    # Non-text: an input border or focus ring must be visible against its field.
    ("border_strong", ["surface"], 1.5),
] + [(role, ["surface", "surface_muted", "selection"], 4.5) for role in SYNTAX]


def luminance(hex_color: str) -> float:
    value = int(hex_color.lstrip("#"), 16)
    channels = [(value >> shift & 0xFF) / 255 for shift in (16, 8, 0)]
    linear = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in channels]
    return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]


def contrast(a: str, b: str) -> float:
    high, low = sorted((luminance(a), luminance(b)), reverse=True)
    return (high + 0.05) / (low + 0.05)


def main() -> int:
    data = json.loads(TOKENS.read_text())
    roles = set(data["roles"])
    failures = []
    rows = []
    for key, theme in data["themes"].items():
        colors = theme["colors"]
        if set(colors) != roles:
            failures.append(f"{key}: roles differ: {sorted(set(colors) ^ roles)}")
            continue
        for foreground, backgrounds, minimum in PAIRS:
            for background in backgrounds:
                ratio = contrast(colors[foreground], colors[background])
                rows.append((key, foreground, background, ratio, minimum))
                if ratio < minimum:
                    failures.append(
                        f"{key}: {foreground} {colors[foreground]} on {background} "
                        f"{colors[background]} is {ratio:.2f}, needs {minimum}")
    if "--table" in sys.argv:
        for key, foreground, background, ratio, minimum in rows:
            print(f"{key:7} {foreground:16} on {background:14} {ratio:5.2f}  (min {minimum})")
    lowest = min(rows, key=lambda row: row[3] / row[4])
    print(f"{len(rows)} pairs checked; tightest: {lowest[0]} {lowest[1]} on {lowest[2]} = {lowest[3]:.2f}")
    for failure in failures:
        print("FAIL", failure)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
