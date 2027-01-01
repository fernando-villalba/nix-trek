#!/usr/bin/env python3
"""Turn a coloured snapshot into a picture (macOS).

    NIX_TREK_SNAPSHOT=120x40 NIX_TREK_SNAPSHOT_COLOR=1 nix-trek | scripts/shot.py out.png
    … | scripts/shot.py --light out.png    # as a light terminal draws it

Only the last frame is drawn. The terminal's own 16 colours (the
`terminal` theme) are drawn from a common palette, dark or light.
"""
import html, os, re, subprocess, sys, tempfile

CW, CH = 8.0, 17.0
LIGHT = "--light" in sys.argv
BG, FG = ("#fafbfc", "#1f2328") if LIGHT else ("#282c34", "#dcdfe4")
# A terminal's own 16, as a common theme has them (One Dark, One Light).
ANSI = (
    ["#383a42", "#e45649", "#50a14f", "#c18401", "#4078f2", "#a626a4", "#0184bc", "#a0a1a7",
     "#696c77", "#e06c75", "#50a14f", "#986801", "#4078f2", "#a626a4", "#0184bc", "#fafafa"]
    if LIGHT else
    ["#282c34", "#e06c75", "#98c379", "#e5c07b", "#61afef", "#c678dd", "#56b6c2", "#abb2bf",
     "#5c6370", "#e06c75", "#98c379", "#e5c07b", "#61afef", "#c678dd", "#56b6c2", "#ffffff"]
)

def idx(i):
    if i >= 232:
        v = 8 + (i - 232) * 10
        return f"#{v:02x}{v:02x}{v:02x}"
    if i >= 16:
        i -= 16
        l = [0, 95, 135, 175, 215, 255]
        return "#%02x%02x%02x" % (l[i // 36], l[i // 6 % 6], l[i % 6])
    return ANSI[i]

def main(out):
    text = sys.stdin.read()
    frames = [f for f in text.split("\n\n") if f.strip()]
    lines = frames[-1].split("\n")
    body, width = [], 0
    for y, line in enumerate(lines):
        x, fg, bg, bold, ul, rev = 0, FG, None, False, False, False
        for m in re.finditer(r"\x1b\[([0-9;]*)m|([^\x1b])", line):
            if m.group(1) is not None:
                c = [int(n or 0) for n in m.group(1).split(";")]
                i = 0
                while i < len(c):
                    n = c[i]
                    if n == 0:
                        fg, bg, bold, ul, rev = FG, None, False, False, False
                    elif n == 1:
                        bold = True
                    elif n == 4:
                        ul = True
                    elif n == 7:
                        rev = True
                    elif n in (38, 48):
                        if c[i + 1] == 2:
                            col = "#%02x%02x%02x" % tuple(c[i + 2 : i + 5]); i += 4
                        else:
                            col = idx(c[i + 2]); i += 2
                        if n == 38: fg = col
                        else: bg = col
                    i += 1
                continue
            ch = m.group(2)
            X, Y = x * CW, y * CH
            # Reverse video: the ink is the background and the other way
            # round, as a terminal draws it.
            saved = (fg, bg)
            if rev:
                fg, bg = (bg or BG), fg
            def rect(x0, y0, w, h, col):
                body.append(f'<rect x="{x0:.2f}" y="{y0:.2f}" width="{w+.15:.2f}" height="{h+.15:.2f}" fill="{col}"/>')
            # A cell's background a little over its neighbours', with
            # crisp edges: softened, the canvas shows through the seams as
            # lines a terminal doesn't draw.
            if bg: body.append(f'<rect x="{X:.2f}" y="{Y:.2f}" width="{CW+.6:.2f}" height="{CH+.6:.2f}" fill="{bg}" shape-rendering="crispEdges"/>')
            low = "▁▂▃▄▅▆▇█"
            if ch == "▀": rect(X, Y, CW, CH / 2, fg)
            elif ch in low:
                h = CH * (low.index(ch) + 1) / 8
                rect(X, Y + CH - h, CW, h, fg)
            elif ch == "━": rect(X, Y + CH / 2 - 1, CW, 2.4, fg)
            elif ch == "─": rect(X, Y + CH / 2 - .4, CW, 1, fg)
            elif ch == "│": rect(X + CW / 2 - .4, Y, 1, CH, fg)
            elif ch != " ":
                w = ' font-weight="bold"' if bold else ""
                body.append(f'<text x="{X:.2f}" y="{Y+12.6:.2f}" fill="{fg}"{w}>{html.escape(ch)}</text>')
            if ul: rect(X, Y + 14.5, CW, 1, fg)
            fg, bg = saved
            x += 1
        width = max(width, x)
    W, H = width * CW, len(lines) * CH
    side = max(W, H)
    svg = (f'<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}">'
           f'<rect width="{side}" height="{side}" fill="{BG}"/>'
           f'<g font-family="JetBrainsMono Nerd Font, Menlo" font-size="13.2">{"".join(body)}</g></svg>')
    with tempfile.TemporaryDirectory() as d:
        p = os.path.join(d, "f.svg")
        open(p, "w").write(svg)
        px = int(min(side * 1.5, 3000))
        subprocess.run(["qlmanage", "-t", "-s", str(px), "-o", d, p], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        k = px / side
        subprocess.run(["magick", p + ".png", "-crop", f"{int(W*k)}x{int(H*k)}+0+0", "+repage", out], check=True)

main([a for a in sys.argv[1:] if a != "--light"][0])
