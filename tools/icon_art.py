"""The icons that Microsoft's sets do not have, put together from their shapes and
in their colours. Each is an SVG body in a 96 x 96 box; {dir} is tools/icons/fluent."""

def lin(name, *stops, d=(0, 0, 1, 1)):
    n = len(stops) - 1
    return (f'<linearGradient id="{name}" x1="{d[0]}" y1="{d[1]}" x2="{d[2]}" y2="{d[3]}">'
            + "".join(f'<stop offset="{i / n:.2f}" stop-color="{c}"/>' for i, c in enumerate(stops)) + "</linearGradient>")

def box(x, y, w, h, r, fill):
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" fill="{fill}"/>'

def dot(x, y, r, fill):
    return f'<circle cx="{x}" cy="{y}" r="{r}" fill="{fill}"/>'

def picture(name, x, y, size, style=""):
    return f'<image style="{style}" href="{{dir}}/{name}.png" x="{x}" y="{y}" width="{size}" height="{size}"/>'

# Fluent UI System Icons, xbox-controller-48
PAD = "M28.863 8.79a5.75 5.75 0 0 1 3.992-.687l2.458.471l.322.072a5.74 5.74 0 0 1 3.711 2.96c3.021 5.938 5.293 10.768 6.206 14.87c.934 4.193.475 7.756-2.06 11.008c-1.75 2.243-4.884 1.799-6.51-.058a545 545 0 0 1-3.897-4.506a4.77 4.77 0 0 0-3.622-1.671H18.536c-1.39 0-2.713.612-3.62 1.67c-.664.776-1.336 1.558-1.992 2.318l-1.905 2.19c-1.627 1.857-4.763 2.3-6.512.057c-2.534-3.252-2.993-6.815-2.06-11.008c.915-4.101 3.187-8.93 6.208-14.87l.158-.29a5.75 5.75 0 0 1 3.875-2.741l2.457-.472a5.75 5.75 0 0 1 3.992.688l.52.306a4.75 4.75 0 0 0 2.403.652h3.88a4.75 4.75 0 0 0 2.403-.652z"

games = (lin("g", "#ff8ad8", "#b04df0", "#5b3fe8") + f'<path transform="scale(2)" d="{PAD}" fill="url(#g)"/>'
         + box(24, 37.5, 17, 5, 2.5, "#fff") + box(30, 31.5, 5, 17, 2.5, "#fff")
         + dot(64, 32.5, 3.4, "#ffd638") + dot(64, 47.5, 3.4, "#4be08a") + dot(56.5, 40, 3.4, "#4cc8ff") + dot(71.5, 40, 3.4, "#ff6a6a"))

terminal = (lin("t", "#4b5563", "#1f2430", "#10131b") + lin("b", "#36d1ff", "#3b7bff", "#8b5cf6", d=(0, 0, 1, 0))
            + '<clipPath id="c"><rect x="6" y="12" width="84" height="72" rx="13"/></clipPath>'
            + f'<g clip-path="url(#c)">{box(6, 12, 84, 72, 0, "url(#t)")}{box(6, 12, 84, 17, 0, "url(#b)")}</g>'
            + '<path d="M22 42L34 53L22 64" fill="none" stroke="#5ff0b0" stroke-width="7" stroke-linecap="round" stroke-linejoin="round"/>'
            + box(43, 61, 26, 7, 3.5, "#fff"))

calculator = (lin("k", "#38c6ff", "#2f7bf5", "#4a45d8") + lin("s", "#ffffff", "#cfeaff") + lin("o", "#ffcf4a", "#ff7a3d")
              + box(14, 6, 68, 84, 14, "url(#k)") + box(24, 16, 48, 20, 6, "url(#s)")
              + "".join(dot(31 + 17 * c, 49 + 14.5 * r, 5.3, "#e8f5ff") for r in range(3) for c in range(2))
              + dot(65, 49, 5.3, "url(#o)") + box(59.7, 58.2, 10.6, 25.1, 5.3, "url(#o)"))

about = (lin("f", "#ffb347", "#ff6a2b", "#d9318f") + box(6, 6, 84, 84, 20, "url(#f)")
         + '<text x="48" y="65.5" text-anchor="middle" font-family="FerrumPlex" font-size="50" fill="#fff">Fe</text>')

fog = (lin("m", "#d5def5", "#9fb0de", d=(0, 0, 1, 0)) + picture("Cloud", 6, -8, 84)
       + box(10, 68, 58, 7, 3.5, "url(#m)") + box(28, 80, 58, 7, 3.5, "url(#m)"))

xo = picture("X", 2, 2, 50) + picture("O", 40, 40, 54, "filter:hue-rotate(215deg) saturate(1.3)")

ART = {"Games": games, "Terminal": terminal, "Calculator": calculator, "About": about, "Fog": fog, "Xo": xo}
