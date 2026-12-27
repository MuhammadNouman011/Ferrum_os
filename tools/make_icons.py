"""Bakes every icon of the desktop into kernel/art/icons.rgba.

    python tools/make_icons.py [preview.png]

App icons are one family: the same tile as the Fe mark, in the colours steel
turns when it is heated (straw, bronze, purple, blue) and plain steel. Only the
Fe tile itself glows. The white glyphs come from Microsoft's Fluent UI System
Icons (tools/icons/*.svg); a few are drawn here.
Needs Pillow, numpy and Microsoft Edge, which renders the SVG.
"""
import os, re, subprocess, sys, tempfile
import numpy as np
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
GLYPHS = os.path.join(HERE, "icons")
OUT = os.path.join(HERE, "..", "kernel", "art", "icons.rgba")
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
PACKAGE = "https://registry.npmjs.org/@fluentui/svg-icons/-/svg-icons-1.1.348.tgz"
SIZE = 96      # pixels stored per icon
SCALE = 4      # drawn this much larger, then averaged down

# top and bottom of each tile
STRAW = ("#dba63f", "#a66a16")
BRONZE = ("#cb6a34", "#873a1b")
PURPLE = ("#8d5fa6", "#52316b")
BLUE = ("#3f86bf", "#1d4c80")
STEEL = ("#73808c", "#3b454f")
GLOW = ("#ffa24c", "#c2471a")

def stroke(d, w, extra=""):
    return f'<path d="{d}" fill="none" stroke="currentColor" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round" {extra}/>'

# drawn for Ferrum, on a 48 x 48 grid
OWN = {
    "prompt": stroke("M9 13 20 24 9 35M25 36H40", 5.5),
    "bricks": "".join(f'<rect x="{x}" y="{y}" width="{w}" height="10" rx="2" fill="currentColor"/>' for x, y, w in
                      ((4, 7, 23), (30, 7, 14), (4, 20, 12), (19, 20, 25), (4, 33, 23), (30, 33, 14))),
    "serpent": stroke("M7 37H31A7 7 0 0 0 31 23H17A7 7 0 0 1 17 9H33", 7.5) + '<circle cx="38" cy="9" r="6" fill="currentColor"/>',
    "xo": stroke("M6 6 20 20M20 6 6 20", 5.5) + '<circle cx="34" cy="34" r="8.5" fill="none" stroke="currentColor" stroke-width="5.5"/>',
}

# name in ui::Icon -> (glyph, tile) or (glyph, None, top colour, bottom colour)
WHITE = ("#ffffff", "#e6ebf2")
CLOUD = ("#e3eaf3", "#a9b9cc")
ICONS = [
    ("Terminal", "prompt", STEEL), ("Files", "folder_48", STRAW), ("Monitor", "pulse_32", STEEL),
    ("Notes", "document_text_48", BRONZE), ("Calculator", "calculator_24", STEEL), ("Paint", "paint_brush_32", PURPLE),
    ("Games", "games_48", PURPLE), ("Settings", "settings_48", STEEL), ("About", "fe", GLOW),
    ("TaskManager", "data_histogram_28", STEEL), ("Lab", "beaker_32", PURPLE), ("Browser", "globe_48", BLUE),
    ("Assistant", "brain_circuit_48", BRONZE), ("Security", "shield_lock_48", BRONZE), ("Network", "wifi_1_24", BLUE),
    ("Clock", "clock_48", STRAW), ("Weather", "weather_partly_cloudy_day_48", BLUE),
    ("Ember", "fire_24", None, "#ffd27a", "#f2602a"), ("Brick", "bricks", None, *WHITE), ("Snake", "serpent", None, *WHITE),
    ("Rocket", "rocket_48", None, *WHITE), ("Xo", "xo", None, *WHITE), ("Cards", "playing_cards_20", None, *WHITE),
    ("Sun", "weather_sunny_48", None, "#ffd466", "#f2a033"), ("Moon", "weather_moon_48", None, "#f1eee0", "#c9cfe0"),
    ("Cloud", "weather_cloudy_48", None, *CLOUD), ("Fog", "weather_fog_48", None, *CLOUD), ("Rain", "weather_rain_48", None, "#d5e3f2", "#7fb0de"),
    ("Snow", "weather_snowflake_48", None, "#f2f8ff", "#a8cdf0"), ("Storm", "weather_thunderstorm_48", None, "#d9dfec", "#e9b94e"),
    ("Music", "music_note_2_24", PURPLE), ("Chat", "chat_multiple_48", BLUE),
    ("PartlyCloudy", "weather_partly_cloudy_day_48", None, "#ffd98a", "#b9c8da"),
]

def glyph(name):
    """(view box size, svg markup painted with currentColor)"""
    if name in OWN:
        return 48, OWN[name]
    path = os.path.join(GLYPHS, name + ".svg")
    if not os.path.exists(path):
        sys.exit(f"{path} is missing: take icons/{name}_filled.svg out of {PACKAGE}")
    svg = open(path, encoding="utf-8").read()
    box = int(re.search(r'viewBox="0 0 (\d+)', svg)[1])
    body = re.sub(r"^.*?<svg[^>]*>|</svg>\s*$", "", svg, flags=re.S)
    return box, re.sub(r'fill="(?!none)[^"]*"', 'fill="currentColor"', body)

def squircle(r):
    """A superellipse: flatter sides and softer corners than a rounded square."""
    t = np.linspace(0, 2 * np.pi, 181)[:-1]
    x = np.sign(np.cos(t)) * np.abs(np.cos(t)) ** (2 / 5) * r + 48
    y = np.sign(np.sin(t)) * np.abs(np.sin(t)) ** (2 / 5) * r + 48
    return "M" + "L".join(f"{a:.2f} {b:.2f}" for a, b in zip(x, y)) + "Z"

def picture(i, name, tile, tint):
    if name == "fe":
        art = ('<text x="48" y="65" text-anchor="middle" font-family="FerrumPlex" font-size="50" fill="#fff4ea">Fe</text>'
               '<text x="13" y="25" font-family="FerrumPlex" font-size="13" fill="#fff4ea">26</text>')
    else:
        box, body = glyph(name)
        k = (61 if tile else 92) / box
        o = 48 - box * k / 2
        defs = body.replace("currentColor", f"url(#g{i})")
        art = f'<g transform="translate({o} {o}) scale({k})" fill="url(#g{i})">{defs}</g>'
        if tile:  # a hairline of shade under the glyph lifts it off the metal
            art = f'<g transform="translate(0 1.4)" opacity=".28" style="color:#000">{art.replace(f"url(#g{i})", "#000")}</g>' + art
        top, bottom = tint
        art = (f'<linearGradient id="g{i}" gradientUnits="userSpaceOnUse" x1="0" y1="{box*.1}" x2="0" y2="{box*.9}">'
               f'<stop stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient>') + art
    if not tile:
        return art
    return (f'<linearGradient id="t{i}" x1="0" y1="0" x2="0" y2="1"><stop stop-color="{tile[0]}"/><stop offset="1" stop-color="{tile[1]}"/></linearGradient>'
            f'<linearGradient id="e{i}" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#fff" stop-opacity=".55"/><stop offset=".45" stop-color="#fff" stop-opacity=".08"/>'
            f'<stop offset="1" stop-color="#000" stop-opacity=".3"/></linearGradient>'
            f'<path d="{squircle(45)}" fill="url(#t{i})"/><path d="{squircle(44.3)}" fill="none" stroke="url(#e{i})" stroke-width="1.4"/>') + art

def main():
    font = os.path.join(HERE, "..", "kernel", "fonts", "IBMPlexSans-SemiBold.ttf")
    cols, px = 8, SIZE * SCALE
    rows = -(-len(ICONS) // cols)
    html = f'<style>@font-face{{font-family:FerrumPlex;src:url("file:///{os.path.abspath(font).replace(chr(92), "/")}")}}body{{margin:0}}svg{{position:absolute}}</style>'
    for i, (_, name, tile, *tint) in enumerate(ICONS):
        html += (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 96" width="{px}" height="{px}" '
                 f'style="left:{i % cols * px}px;top:{i // cols * px}px">{picture(i, name, tile, tint or WHITE)}</svg>')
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
        t[..., :3] *= t[..., 3:] / 255                     # premultiply, then average SCALE x SCALE blocks
        t = t.reshape(SIZE, SCALE, SIZE, SCALE, 4).mean((1, 3))
        data += np.minimum(t, t[..., 3:]).round().astype("u1").tobytes()
    if len(sys.argv) > 1:
        preview(data, sys.argv[1])
    else:
        open(OUT, "wb").write(data)
    print(len(ICONS), "icons,", len(data), "bytes")

def preview(data, path):
    a = np.frombuffer(data, "u1").reshape(-1, SIZE, SIZE, 4)
    sheet = Image.new("RGB", (8 * 130, 4 * 130 + 170), "#2a2d36")
    for i, p in enumerate(a):
        im = Image.fromarray(p, "RGBa").convert("RGBA")
        sheet.paste(im, (i % 8 * 130 + 17, i // 8 * 130 + 17), im)
        for row, s in enumerate((40, 24)):                 # taskbar and title bar sizes
            q = Image.fromarray(p, "RGBa").resize((s, s), Image.BOX).convert("RGBA")
            sheet.paste(q, (i % 32 * 32 + 8 if s == 24 else i % 26 * 40 + 2, 540 + row * 90 + (45 if s == 40 and i > 25 else 0)), q)
    sheet.save(path)

main()
