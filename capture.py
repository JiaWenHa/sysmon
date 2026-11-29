#!/usr/bin/env python3
"""Capture sysmon TUI pages as PNG screenshots (via pyte + Pillow)."""
import os, pty, time, select, struct, fcntl, termios, codecs, sys
import pyte
from PIL import Image, ImageDraw, ImageFont

BIN = './target/release/sysmon'
MONO = '/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf'
MONO_B = '/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf'
CJK = '/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf'

# macOS-dark canvas + default terminal fg
CANVAS = (30, 30, 30)          # #1E1E1E
FG_DEF = (205, 205, 205)

# pyte named-color fallback (basic 16 + bright variants)
NAMED = {
    'black': (0, 0, 0), 'red': (255, 69, 58), 'green': (48, 209, 88),
    'yellow': (255, 214, 10), 'blue': (10, 132, 255), 'magenta': (191, 90, 242),
    'cyan': (10, 132, 255), 'white': (242, 242, 247),
    'brightblack': (128, 128, 128), 'brightred': (255, 69, 58),
    'brightgreen': (48, 209, 88), 'brightyellow': (255, 159, 10),
    'brightblue': (64, 156, 255), 'brightmagenta': (191, 90, 242),
    'brightcyan': (100, 210, 255), 'brightwhite': (255, 255, 255),
    'brown': (255, 214, 10), 'gray': (152, 152, 157),
}

CELL_W = 9
CELL_H = 19
MONO_SIZE = 15
CJK_SIZE = 14


def parse_color(c):
    if c is None or c == 'default':
        return None
    if isinstance(c, str) and len(c) == 6:
        try:
            return tuple(int(c[i:i + 2], 16) for i in (0, 2, 4))
        except ValueError:
            pass
    if c in NAMED:
        return NAMED[c]
    return None


def render_screen(keys, rows, cols, wait, lang='zh_CN.UTF-8'):
    env = dict(os.environ)
    env['LANG'] = lang
    env['LC_ALL'] = lang
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir('/home/jason/deepseek_ws/sysmon')
        os.environ['LANG'] = lang
        os.environ['LC_ALL'] = lang
        os.execve(BIN, [BIN], dict(os.environ))

    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', rows, cols, 0, 0))
    screen = pyte.Screen(cols, rows)
    stream = pyte.Stream(screen)
    decoder = codecs.getincrementaldecoder('utf-8')('replace')

    start = time.time()
    keys = sorted(keys, key=lambda k: k[0])
    ki = 0
    while time.time() - start < wait:
        now = time.time() - start
        while ki < len(keys) and now >= keys[ki][0]:
            try:
                os.write(fd, keys[ki][1].encode())
            except OSError:
                pass
            ki += 1
        r, _, _ = select.select([fd], [], [], 0.05)
        if fd in r:
            try:
                data = os.read(fd, 65536)
            except OSError:
                break
            if not data:
                break
            text = decoder.decode(data)
            if text:
                stream.feed(text)
    try:
        os.write(fd, b'q')
    except OSError:
        pass
    time.sleep(0.2)
    try:
        os.close(fd)
    except OSError:
        pass
    try:
        os.waitpid(pid, 0)
    except Exception:
        pass
    return screen


def screen_to_png(screen, path, pad=12):
    n_lines = screen.lines
    n_cols = screen.columns
    W = n_cols * CELL_W + pad * 2
    H = n_lines * CELL_H + pad * 2
    img = Image.new('RGB', (W, H), CANVAS)
    draw = ImageDraw.Draw(img)

    mono = ImageFont.truetype(MONO, MONO_SIZE)
    mono_b = ImageFont.truetype(MONO_B, MONO_SIZE)
    cjk = ImageFont.truetype(CJK, CJK_SIZE)

    # preload font cache
    fonts = {}

    def get_font(ch, bold):
        if ord(ch) >= 0x2E80:
            return cjk
        return mono_b if bold else mono

    for line, rowdict in screen.buffer.items():
        if line >= n_lines:
            continue
        for col, ch in rowdict.items():
            if col >= n_cols:
                continue
            x = pad + col * CELL_W
            y = pad + line * CELL_H
            # background
            bgc = parse_color(ch.bg)
            if bgc is not None:
                draw.rectangle([x, y, x + CELL_W - 1, y + CELL_H - 1], fill=bgc)
            # character
            data = ch.data
            if not data or data == ' ':
                continue
            fgc = parse_color(ch.fg) or FG_DEF
            font = get_font(data, ch.bold)
            draw.text((x, y), data, font=font, fill=fgc)

    img.save(path)
    return path


def capture(name, keys, lang='zh_CN.UTF-8', rows=44, cols=130, wait=4.0, outdir='screenshots'):
    os.makedirs(outdir, exist_ok=True)
    screen = render_screen(keys, rows, cols, wait, lang=lang)
    out = os.path.join(outdir, name + '.png')
    screen_to_png(screen, out)
    print('saved', out, f'({cols}x{rows})')


if __name__ == '__main__':
    # 注意：概览页包含主机名等敏感信息，默认不生成、不上传。
    capture('02-processes', [(1.0, '4')], wait=4.0)
    capture('03-network', [(1.0, '7')], wait=4.5)
