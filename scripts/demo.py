"""Turns docs/demo/demo.tape into the README's demo. scripts/demo.sh runs it.

  demo.py tape  <tape> <work>   write <work>/demo.tape for VHS, and
                                <work>/moments.json: what each mark does
  demo.py cut   <work> <out.mp4> [--music song] [--gif out.gif]
                [--bare] [--gif-width px] [--gif-fps n] [--gif-quality q]
                                edit VHS's <work>/raw.mp4: camera moves,
                                captions, keys, a title and an end card;
                                --bare leaves out the cards and the fade,
                                for a clip that loops
  demo.py social <frame.png> <out.png>
                                GitHub's social preview (1280x640) from a
                                frame of the cut: the app, with the name and
                                what it's for in a band, so a link's
                                thumbnail says what it is

Each run of Caption / Camera / Key lines in the tape is one moment. It
becomes keystrokes to tmux, typed while VHS isn't recording, that change a
number in tmux's status line. The cut finds those changes in the video, so
it knows when each moment happened even though the app takes its own time.
"""

import json
import math
import os
import re
import subprocess
import sys

OUT_W, OUT_H = 1920, 1080
BAND = 120                      # the caption strip under the terminal
VIEW_W, VIEW_H = OUT_W, OUT_H - BAND
TITLE = 3.0                     # seconds of title card before the app
END_MIN = 6.0                   # the end card lasts at least this long
MOVE = 0.8                      # seconds a camera move takes
FADE = 0.35                     # caption and key fades
KEY_SHOWN = 1.4

BG = (30, 30, 46)               # Catppuccin Mocha base
CRUST = (17, 17, 27)
TEXT = (205, 214, 244)
SUBTEXT = (166, 173, 200)
SURFACE = (49, 50, 68)
BLUE = (137, 180, 250)

DIRECTIVE = re.compile(r'^(Caption|Camera|Key|Fast)\b\s*(.*)$')


# ── tape ────────────────────────────────────────────────────────────────

def tape(src, work):
    lines = open(src).read().splitlines()
    out, moments, block = [], [], None
    hidden, shown_yet = False, False

    def flush():
        nonlocal block
        if block is None:
            return
        n = len(moments) + 1
        block['mark'] = n
        block['at_start'] = not shown_yet
        moments.append(block)
        # The number fills the line, so the change is easy to see.
        mark = ['Ctrl+B', 'Type@1ms ":"', f'Type@1ms "set -g @mark \'{f"{n} " * 60}\'"',
                'Enter', 'Sleep 0.2s']
        out.extend(mark if hidden else ['Hide', *mark, 'Show'])
        block = None

    for line in lines:
        m = DIRECTIVE.match(line.strip())
        if m:
            block = block or {}
            kind, arg = m.group(1), m.group(2).strip()
            if kind == 'Caption':
                block['caption'] = json.loads(arg)
            elif kind == 'Key':
                block['key'] = json.loads(arg)
            elif kind == 'Fast':
                block['fast'] = float(arg)
            elif arg == 'wide':
                block['camera'] = [0.5, 0.5, 1.0]
            else:
                cx, cy, z = (float(v) for v in arg.split())
                block['camera'] = [cx, cy, z]
            continue
        flush()
        word = line.strip().split(' ')[0]
        if word == 'Hide':
            hidden = True
        elif word == 'Show':
            hidden, shown_yet = False, True
        out.append(line)
    flush()

    settings = {}
    for line in lines:
        m = re.match(r'^Set (\w+) (.+)$', line.strip())
        if m:
            settings[m.group(1)] = m.group(2).strip('"')
    open(os.path.join(work, 'demo.tape'), 'w').write('\n'.join(out) + '\n')
    json.dump({'moments': moments, 'padding': int(settings.get('Padding', 0))},
              open(os.path.join(work, 'moments.json'), 'w'), indent=1)


# ── cut ─────────────────────────────────────────────────────────────────

def probe(path):
    r = subprocess.run(['ffprobe', '-v', 'error', '-select_streams', 'v:0',
                        '-show_entries', 'stream=width,height,r_frame_rate',
                        '-of', 'json', path], capture_output=True, check=True)
    s = json.loads(r.stdout)['streams'][0]
    num, den = s['r_frame_rate'].split('/')
    return s['width'], s['height'], float(num) / float(den)


def duration(path):
    r = subprocess.run(['ffprobe', '-v', 'error', '-show_entries', 'format=duration',
                        '-of', 'csv=p=0', path], capture_output=True, check=True)
    return float(r.stdout)


def frames(path, w, h):
    import numpy as np
    p = subprocess.Popen(['ffmpeg', '-v', 'error', '-i', path, '-f', 'rawvideo',
                          '-pix_fmt', 'rgb24', '-'], stdout=subprocess.PIPE)
    size = w * h * 3
    while True:
        buf = p.stdout.read(size)
        if len(buf) < size:
            break
        yield np.frombuffer(buf, np.uint8).reshape(h, w, 3)
    p.wait()


def status_band(frame):
    """The rows of tmux's status line: mostly its colour, under the text."""
    import numpy as np
    h = frame.shape[0]
    median = np.median(frame, axis=1)
    rows = np.where(np.abs(median - np.array([24, 24, 37])).sum(axis=1) < 8)[0]
    rows = rows[rows > h // 2]
    if len(rows) == 0:
        sys.exit('demo: no tmux status line found in the video')
    # The last run of such rows: the app may paint a row above in that
    # colour too.
    top = int(rows.max())
    while top - 1 in rows:
        top -= 1
    return top, int(rows.max()) + 1


def find_marks(raw, w, h):
    """Frames where the status line changes and then stays changed: a
    frame caught mid-change isn't a mark."""
    import numpy as np
    top = bottom = None
    marks, kept, pending = [], None, None
    count = 0
    for i, f in enumerate(frames(raw, w, h)):
        count = i + 1
        if top is None:
            top, bottom = status_band(f)
        # The left of it: the mark's digits are there, and only they change.
        band = f[top:bottom, :w // 3:2].astype(np.int16)
        if kept is None:
            kept = band
            continue
        if pending is not None:
            if np.abs(band - pending[1]).mean() < 0.3:
                marks.append(pending[0])
                kept = band
            pending = None
        if np.abs(band - kept).mean() > 3:  # new digits; compression noise is ~1
            pending = (i, band)
    return marks, (top, bottom), count


def ease(x):
    x = min(max(x, 0.0), 1.0)
    return 4 * x ** 3 if x < 0.5 else 1 - (-2 * x + 2) ** 3 / 2


def fonts():
    from PIL import ImageFont
    found = {}
    for d in os.environ.get('DEMO_FONTS', '').split(':'):
        for root, _, files in os.walk(d):
            for f in files:
                found[f] = os.path.join(root, f)

    def pick(*names):
        for n in names:
            if n in found:
                return found[n]
        sys.exit(f'demo: none of these fonts found: {names}')
    sans = pick('Inter-SemiBold.otf', 'Inter-SemiBold.ttf', 'InterVariable.ttf', 'Inter.ttc')
    mono = pick('JetBrainsMono-Bold.ttf')

    def face(path, size):
        f = ImageFont.truetype(path, size)
        try:
            f.set_variation_by_name('SemiBold')
        except Exception:
            pass
        return f
    return lambda size: face(sans, size), lambda size: ImageFont.truetype(mono, size)


def cut(work, out, music, gif, bare=False, gif_width=800, gif_fps=10, gif_quality=80):
    import numpy as np
    from PIL import Image, ImageDraw

    raw = os.path.join(work, 'raw.mp4')
    meta = json.load(open(os.path.join(work, 'moments.json')))
    moments, pad = meta['moments'], meta['padding']
    w, h, fps = probe(raw)

    changes, (band_top, band_bottom), count = find_marks(raw, w, h)
    later = [m for m in moments if not m['at_start']]
    if len(changes) != len(later):
        sys.exit(f'demo: {len(later)} marks in the tape, {len(changes)} found in the video '
                 f'(at frames {changes})')
    for m in moments:
        m['t'] = 0.0
    for m, f in zip(later, changes):
        m['t'] = f / fps

    # Fast lines speed the video up from where they are: times from here
    # on are the edited video's, not the recording's.
    speeds = sorted((m['t'], m['fast']) for m in moments if 'fast' in m)

    def edited(raw_t):
        done, last, speed = 0.0, 0.0, 1.0
        for at, s in speeds:
            if at >= raw_t:
                break
            done, last, speed = done + (at - last) / speed, at, s
        return done + (raw_t - last) / speed

    def recorded(t):
        done, last, speed = 0.0, 0.0, 1.0
        for at, s in speeds:
            step = (at - last) / speed
            if done + step >= t:
                break
            done, last, speed = done + step, at, s
        return last + (t - done) * speed

    fast = [(edited(at), s) for at, s in speeds]
    for m in moments:
        m['t'] = edited(m['t'])
    raw_len = edited(count / fps)

    # A clip opens on the app and ends on it, so its loop starts again
    # without a card or a fade between.
    title_len = 0.0 if bare else TITLE
    total = raw_len + 0.4 if bare else duration(music) if music else TITLE + raw_len + END_MIN
    end_at = math.inf if bare else max(TITLE + raw_len, total - END_MIN)
    if not bare and total - (TITLE + raw_len) < 3.0:
        sys.exit(f'demo: the recording is {raw_len:.1f}s; with the title and end cards '
                 f'it needs to be under {total - TITLE - 3.0:.1f}s for {total:.1f}s of music')

    # The terminal, without tmux's status line, padded so the camera can
    # look past its edges.
    cx0, cy0, cw, ch = pad, pad, w - 2 * pad, band_top - pad
    aspect = VIEW_W / VIEW_H

    def rect(cam):
        cx, cy, z = cam
        rw = cw / z
        rh = rw / aspect
        x = cx0 + cx * cw - rw / 2
        y = cy0 + cy * ch - rh / 2
        if z > 1:
            x = min(max(x, cx0), cx0 + cw - rw)
            y = min(max(y, cy0), cy0 + ch - rh) if rh <= ch else cy0 + (ch - rh) / 2
        return x, y, rw

    cams = [(m['t'], m['camera']) for m in moments if 'camera' in m]

    def between(a, b, k):
        return (a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k,
                math.exp(math.log(a[2]) + (math.log(b[2]) - math.log(a[2])) * k))

    # Where each move starts: wherever the one before had got to.
    starts = [rect(cams[0][1])]
    for i in range(1, len(cams)):
        at, prev_at = cams[i][0], cams[i - 1][0]
        k = ease((at - prev_at) / MOVE)
        starts.append(between(starts[i - 1], rect(cams[i - 1][1]), k))

    def camera(t):
        i = max([j for j, (at, _) in enumerate(cams) if at <= t] or [0])
        at, cam = cams[i]
        k = ease((t - at) / MOVE)
        return between(starts[i], rect(cam), k)

    captions = [(m['t'], m['caption']) for m in moments if 'caption' in m]
    keys = [(m['t'], m['key']) for m in moments if 'key' in m]
    sans, mono = fonts()

    def text_layer(text, size_max):
        size = size_max
        while True:
            f = sans(size)
            if f.getlength(text) < OUT_W - 2 * 72 - 220 or size < 24:
                return f
            size -= 2

    def band_image(t):
        img = Image.new('RGB', (OUT_W, BAND), CRUST)
        d = ImageDraw.Draw(img)
        shown = [(at, c) for at, c in captions if at <= t]
        if shown:
            i = len(shown) - 1
            at, c = shown[i]
            k = ease((t - at) / FADE)
            if k < 1 and i > 0:
                prev = shown[i - 1][1]
                f = text_layer(prev, 40)
                d.text((72, BAND // 2), prev, font=f, anchor='lm', fill=mix(CRUST, TEXT, 1 - k))
            f = text_layer(c, 40)
            d.text((72, BAND // 2), c, font=f, anchor='lm', fill=mix(CRUST, TEXT, k))
        now = [s for at, s in fast if at <= t]
        if now and now[-1] > 1:
            f = sans(34)
            label = f'{now[-1]:g}× speed'
            tw = f.getlength(label)
            x1, y0, bh = OUT_W - 72, (BAND - 64) // 2, 64
            d.rounded_rectangle((x1 - tw - 48, y0, x1, y0 + bh), radius=14, fill=SURFACE)
            d.text((x1 - tw / 2 - 24, y0 + bh / 2), label, font=f, anchor='mm', fill=SUBTEXT)
        for at, label in keys:
            if at <= t < at + KEY_SHOWN + FADE:
                k = min(ease((t - at) / FADE), ease((at + KEY_SHOWN + FADE - t) / FADE))
                f = mono(44)
                tw = max(f.getlength(label), 30)
                bw, bh = tw + 56, 72
                x1, y0 = OUT_W - 72, (BAND - bh) // 2
                d.rounded_rectangle((x1 - bw, y0, x1, y0 + bh), radius=14,
                                    fill=mix(CRUST, SURFACE, k), outline=mix(CRUST, BLUE, k), width=3)
                d.text((x1 - bw / 2, y0 + bh / 2), label, font=f, anchor='mm', fill=mix(CRUST, TEXT, k))
        return img

    def card(title, line, mono_line):
        img = Image.new('RGB', (OUT_W, OUT_H), CRUST)
        d = ImageDraw.Draw(img)
        d.text((OUT_W / 2, OUT_H / 2 - 70), title, font=mono(120), anchor='mm', fill=TEXT)
        if mono_line:
            f = mono(40)
            tw = f.getlength(line)
            box = (OUT_W / 2 - tw / 2 - 40, OUT_H / 2 + 40, OUT_W / 2 + tw / 2 + 40, OUT_H / 2 + 130)
            d.rounded_rectangle(box, radius=16, fill=SURFACE)
            d.text((OUT_W / 2, OUT_H / 2 + 85), line, font=f, anchor='mm', fill=BLUE)
        else:
            d.text((OUT_W / 2, OUT_H / 2 + 70), line, font=sans(44), anchor='mm', fill=SUBTEXT)
        return np.asarray(img).astype(np.float32)

    title = card('nix-trek', 'See how your Nix system fits together', False)
    end = card('nix-trek', 'nix run github:fernando-villalba/nix-trek', True)

    margin = 300
    padded = np.empty((h + 2 * margin, w + 2 * margin, 3), np.uint8)
    padded[:] = BG

    def view(frame, t):
        padded[margin:margin + h, margin:margin + w] = frame
        padded[margin + band_top:margin + h, margin:margin + w] = BG
        x, y, rw = camera(t)
        rh = rw / aspect
        x = min(max(x, -margin), w + margin - rw)
        y = min(max(y, -margin), h + margin - rh)
        img = Image.fromarray(padded)
        v = img.resize((VIEW_W, VIEW_H), Image.LANCZOS,
                       box=(x + margin, y + margin, x + margin + rw, y + margin + rh))
        canvas = Image.new('RGB', (OUT_W, OUT_H), CRUST)
        canvas.paste(v, (0, 0))
        canvas.paste(band_image(t), (0, VIEW_H))
        return np.asarray(canvas).astype(np.float32)

    enc = ['ffmpeg', '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgb24',
           '-s', f'{OUT_W}x{OUT_H}', '-r', str(fps), '-i', '-']
    if music:
        enc += ['-i', music, '-af', f'afade=t=out:st={total - 2.5}:d=2.5', '-c:a', 'aac', '-b:a', '192k']
    enc += ['-t', f'{total:.3f}', '-c:v', 'libx264', '-preset', 'slow', '-crf', '18',
            '-pix_fmt', 'yuv420p', '-movflags', '+faststart', out]
    p = subprocess.Popen(enc, stdin=subprocess.PIPE)

    src = frames(raw, w, h)
    last, at, n = next(src), 0, int(round(total * fps))
    for i in range(n):
        t = i / fps
        rt = t - title_len
        want = min(max(int(recorded(min(max(rt, 0.0), raw_len)) * fps), 0), count - 1)
        while at < want:
            last, at = next(src, last), at + 1
        app_t = min(max(rt, 0.0), raw_len)
        frame = view(last, app_t)
        if t < title_len:
            frame = mix_arr(title, frame, ease((t - (TITLE - 0.6)) / 0.6))
        if t >= end_at:
            frame = mix_arr(frame, end, ease((t - end_at) / 0.8))
        if not bare and t > total - 2.5:
            frame = frame * (1 - ease((t - (total - 2.5)) / 2.5))
        p.stdin.write(frame.clip(0, 255).astype(np.uint8).tobytes())
    p.stdin.close()
    if p.wait():
        sys.exit('demo: ffmpeg failed')

    if gif:
        # gifski picks a palette per frame: ffmpeg's one palette for the
        # whole clip turned the store bar's green to olive.
        import tempfile
        with tempfile.TemporaryDirectory() as frames_dir:
            subprocess.run(['ffmpeg', '-v', 'error', '-y', '-i', out, '-vf',
                            f'fps={gif_fps},scale={gif_width}:-1:flags=lanczos',
                            os.path.join(frames_dir, 'f%05d.png')], check=True)
            pngs = sorted(os.path.join(frames_dir, f) for f in os.listdir(frames_dir))
            subprocess.run(['gifski', '--quiet', '--fps', str(gif_fps), '--quality', str(gif_quality),
                            '-o', gif, *pngs], check=True)

    for m in moments:
        print(f"{m['t'] + title_len:6.2f}s  " + '  '.join(f'{k}={m[k]}' for k in ('caption', 'camera', 'key') if k in m))


def social(frame, out):
    from PIL import Image, ImageDraw
    sans, mono = fonts()
    shot = Image.open(frame).convert('RGB').crop((0, 0, OUT_W, VIEW_H))
    img = shot.resize((1280, round(VIEW_H * 1280 / OUT_W)), Image.LANCZOS).crop((0, 0, 1280, 640))
    band_h = 150
    band = Image.new('RGB', (1280, band_h), CRUST)
    img.paste(band, (0, 640 - band_h))
    d = ImageDraw.Draw(img)
    d.line((0, 640 - band_h, 1280, 640 - band_h), fill=BLUE, width=3)
    y = 640 - band_h / 2
    d.text((56, y), 'nix-trek', font=mono(64), anchor='lm', fill=TEXT)
    x = 56 + mono(64).getlength('nix-trek') + 44
    d.text((x, y - 20), 'See how your Nix system fits together', font=sans(34), anchor='lm', fill=TEXT)
    d.text((x, y + 24), "what's on it, why it's there, what changed", font=sans(28), anchor='lm', fill=SUBTEXT)
    img.save(out)


def mix(a, b, k):
    return tuple(int(x + (y - x) * k) for x, y in zip(a, b))


def mix_arr(a, b, k):
    return a + (b - a) * k


if __name__ == '__main__':
    args = sys.argv[1:]
    if args[:1] == ['tape']:
        tape(args[1], args[2])
    elif args[:1] == ['social']:
        social(args[1], args[2])
    elif args[:1] == ['cut']:
        music = gif = None
        bare, gif_width, gif_fps, gif_quality = False, 800, 10, 80
        rest = []
        it = iter(args[1:])
        for a in it:
            if a == '--music':
                music = next(it)
            elif a == '--gif':
                gif = next(it)
            elif a == '--bare':
                bare = True
            elif a == '--gif-width':
                gif_width = int(next(it))
            elif a == '--gif-fps':
                gif_fps = int(next(it))
            elif a == '--gif-quality':
                gif_quality = int(next(it))
            else:
                rest.append(a)
        cut(rest[0], rest[1], music, gif, bare, gif_width, gif_fps, gif_quality)
    else:
        sys.exit(__doc__)
