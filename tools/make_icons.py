"""Bakes every icon of the desktop into kernel/art/icons.rgba.

    python tools/make_icons.py [preview.png]

The pictures are in tools/icons/fluent; the few that Microsoft does not draw are put
together in tools/icon_art.py. With a preview path the
sheet is written there and icons.rgba is left alone.
Needs Pillow, numpy and Microsoft Edge, which renders the SVG.
"""
import os, re, subprocess, sys, tempfile
import numpy as np
from PIL import Image
from icon_art import ART

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "kernel", "art", "icons.rgba")
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
SIZE = 128     # pixels stored per icon, ART in kernel/src/ui.rs
SCALE = 4      # drawn this much larger, then averaged down

# in the order of ui::Icon
ICONS = """
    Terminal Files Monitor Notes Calculator Paint Games Settings About TaskManager Lab Browser
    Assistant Security Network Clock Weather Ember Brick Snake Rocket Xo Cards
    Sun Moon Cloud Fog Rain Snow Storm Music Chat PartlyCloudy Apps Refresh
    Schedule Vault Library Dinner Link Lock Scan Camera
""".split()
PICTURES = os.path.join(HERE, "icons", "fluent").replace("\\", "/")
DOCK = "Apps Files Browser Assistant Games Weather Music Notes Terminal Settings".split()

def main():
    font = os.path.join(HERE, "..", "kernel", "fonts", "IBMPlexSans-SemiBold.ttf")
    cols, px = 8, SIZE * SCALE
    rows = -(-len(ICONS) // cols)
    html = f'<style>@font-face{{font-family:FerrumPlex;src:url("file:///{os.path.abspath(font).replace(chr(92), "/")}")}}body{{margin:0}}svg,img{{position:absolute}}</style>'
    for i, name in enumerate(ICONS):
        place = f'left:{i % cols * px}px;top:{i // cols * px}px;width:{px}px;height:{px}px'
        if name in ART:
            body = ART[name].replace("{dir}", "file:///" + PICTURES)
            for part in set(re.findall(r'id="(\w+)"', body)):         # every icon keeps its own colours
                body = body.replace(f'id="{part}"', f'id="{name}{part}"').replace(f"url(#{part})", f"url(#{name}{part})")
            html += f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 96" style="{place}">{body}</svg>'
        else:
            kind = next(k for k in ("svg", "png") if os.path.exists(f"{PICTURES}/{'Weather' == name and 'PartlyCloudy' or name}.{k}"))
            html += f'<img src="file:///{PICTURES}/{"PartlyCloudy" if name == "Weather" else name}.{kind}" style="{place}">'
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        page, shot = os.path.join(tmp, "icons.html"), os.path.join(tmp, "icons.png")
        open(page, "w", encoding="utf-8").write(html)
        subprocess.run([EDGE, "--headless=new", f"--user-data-dir={os.path.join(tmp, 'edge')}", "--default-background-color=00000000",
                        "--allow-file-access-from-files", "--virtual-time-budget=3000", f"--window-size={cols * px},{rows * px + 200}",
                        f"--screenshot={shot}", "file:///" + page.replace("\\", "/")], capture_output=True, timeout=60)
        im = np.asarray(Image.open(shot).convert("RGBA")).astype(float)
    data = b""
    for i in range(len(ICONS)):
        y, x = i // cols * px, i % cols * px
        t = im[y:y + px, x:x + px].copy()
        t[..., :3] *= t[..., 3:] / 255                     # premultiplied from here on
        t = fit(t)
        data += np.minimum(t, t[..., 3:]).round().astype("u1").tobytes()
    if len(sys.argv) > 1:
        preview(data, sys.argv[1])
    else:
        open(OUT, "wb").write(data)
    print(len(ICONS), "icons,", len(data), "bytes")

def fit(t):
    """Centres the picture and gives it the visual size of the others: full squares a little smaller."""
    ys, xs = np.where(t[..., 3] > 8)
    t = t[ys.min():ys.max() + 1, xs.min():xs.max() + 1]
    h, w = t.shape[:2]
    full = (t[..., 3] > 128).mean() * min(h, w) / max(h, w)
    k = (SIZE - 4 - 16 * max(0, full - .6) / .4) / max(h, w)
    size = max(1, round(w * k)), max(1, round(h * k))
    out = np.zeros((SIZE, SIZE, 4))
    x, y = (SIZE - size[0]) // 2, (SIZE - size[1]) // 2
    for c in range(4):
        out[y:y + size[1], x:x + size[0], c] = np.asarray(Image.fromarray(t[..., c].astype("f4")).resize(size, Image.BOX))
    return out

def preview(data, path):
    a = np.frombuffer(data, "u1").reshape(-1, SIZE, SIZE, 4)
    def put(i, x, y, s):
        im = Image.fromarray(a[i], "RGBa").resize((s, s), Image.BOX).convert("RGBA")
        sheet.paste(im, (x, y), im)
    cell, rows = SIZE + 16, -(-len(a) // 8)
    sheet = Image.new("RGB", (8 * cell, rows * cell + 420), "#2a2d36")
    sheet.paste("#eef1f6", (0, rows * cell + 210, 8 * cell, rows * cell + 420))
    for i in range(len(a)):
        put(i, i % 8 * cell + 8, i // 8 * cell + 8, SIZE)
    for top in (rows * cell, rows * cell + 210):               # on dark, then on light
        for k, name in enumerate(DOCK):
            put(ICONS.index(name), k * 66 + 8, top + 8, 56)
        for i in range(len(a)):
            put(i, i % 24 * 48 + 4, top + 74 + i // 24 * 46, 40)
            put(i, i * 32 + 4, top + 174, 24)
    sheet.save(path)

main()
