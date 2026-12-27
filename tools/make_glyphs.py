"""Bakes the small line symbols (Wi-Fi, lock, search...) into kernel/art/glyphs.a8.

    python tools/make_glyphs.py

One byte of coverage per pixel, 20 x 20 per symbol, in the order of ui::Glyph.
The drawings are Microsoft's Fluent UI System Icons (tools/icons/glyphs/*.svg).
Needs Pillow, numpy and Microsoft Edge, which renders the SVG.
"""
import os, re, subprocess, tempfile
import numpy as np
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
SIZE, SCALE = 20, 8
GLYPHS = """wifi_1 wifi_off shield_checkmark shield_dismiss speaker_2 speaker_mute weather_moon dark_theme alert_off
image camera brightness_high power lock_closed arrow_clockwise search eye arrow_right person delete add document_text
code dismiss desktop window_console info""".split()

px = SIZE * SCALE
html = "<style>body{margin:0;background:#fff}svg{position:absolute}</style>"
for i, name in enumerate(GLYPHS):
    svg = open(os.path.join(HERE, "icons", "glyphs", name + "_20_regular.svg"), encoding="utf-8").read()
    body = re.sub(r'fill="(?!none)[^"]*"', 'fill="#000"', re.sub(r"^.*?<svg[^>]*>|</svg>\s*$", "", svg, flags=re.S))
    html += f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" width="{px}" height="{px}" style="left:{i % 8 * px}px;top:{i // 8 * px}px">{body}</svg>'
rows = -(-len(GLYPHS) // 8)
with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
    page, shot = os.path.join(tmp, "g.html"), os.path.join(tmp, "g.png")
    open(page, "w", encoding="utf-8").write(html)
    subprocess.run([EDGE, "--headless=new", f"--user-data-dir={os.path.join(tmp, 'edge')}", f"--window-size={8 * px},{rows * px + 200}",
                    "--force-device-scale-factor=1", f"--screenshot={shot}", "file:///" + page.replace("\\", "/")], capture_output=True, timeout=60)
    im = 255 - np.asarray(Image.open(shot).convert("L")).astype(float)
data = b""
for i in range(len(GLYPHS)):
    y, x = i // 8 * px, i % 8 * px
    data += im[y:y + px, x:x + px].reshape(SIZE, SCALE, SIZE, SCALE).mean((1, 3)).round().astype("u1").tobytes()
open(os.path.join(HERE, "..", "kernel", "art", "glyphs.a8"), "wb").write(data)
print(len(GLYPHS), "symbols,", len(data), "bytes")
