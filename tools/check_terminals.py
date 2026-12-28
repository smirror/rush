"""Opt-in static macOS check: iTerm2 and Apple Terminal, one test window each.

Requires Apple Events for iTerm2, window capture permission and local Tesseract.
Never capture the desktop or use the general pasteboard. Close Terminal before use.
"""
import binascii
import json
import os
from pathlib import Path
import select
import shlex
import struct
import subprocess
import tempfile
import time
import zlib


def run(*args):
    return subprocess.run(args, check=True, text=True, capture_output=True, timeout=15).stdout.strip()


def png(single=None):
    def chunk(kind, data):
        return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', binascii.crc32(kind + data))
    row = b'\0' + bytes(single or (246, 24, 175))*48 + bytes(single or (24, 222, 90))*48
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', 96, 48, 8, 2, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(row*48)) + chunk(b'IEND', b''))


def colors(shot):
    bmp = shot.with_suffix('.bmp')
    run('sips', '-s', 'format', 'bmp', shot, '--out', bmp)
    data = bmp.read_bytes()
    offset, = struct.unpack_from('<I', data, 10)
    bits, = struct.unpack_from('<H', data, 28)
    assert bits in (24, 32), bits
    pink = green = 0
    for i in range(offset, len(data)-2, bits//8):
        b, g, r = data[i:i+3]
        if r > 190 and g < 95 and b > 120:
            pink += 1
        if r < 95 and g > 160 and b < 145:
            green += 1
    return pink, green


def marked_window(marker):
    # The only window identifiers returned are those carrying our random title.
    script = '''ObjC.import('CoreGraphics');
    const windows=ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo(1,0)));
    JSON.stringify(windows.filter(w=>w.kCGWindowLayer===0 && (w.kCGWindowName||'').includes(%s)).map(w=>w.kCGWindowNumber))''' % json.dumps(marker)
    return json.loads(run('osascript', '-l', 'JavaScript', '-e', script))


def verify(root, iterm, *, case=None, size=164, inspect=None):
    marker = root.name + ('-' + case if case else ('-inline' if iterm else '-text'))
    launcher = root / (marker + '.command')
    fifo = root / (marker + '.ready')
    done = root / (marker + '.done')
    os.mkfifo(fifo)
    fd = os.open(fifo, os.O_RDWR | os.O_NONBLOCK)
    home = shlex.quote(str(root))
    binary = shlex.quote(str(Path('target/debug/rush').resolve(strict=True)))
    launcher.write_text(f'''#!/bin/sh
cd {home} || exit 1
export HOME={home} TMPDIR={home}
printf '\\033]0;{marker}\\007'
{'unset TERM_PROGRAM; export TERM=xterm-256color' if case=='fallback' else ''}
{binary} view.rush || exit 2
printf 'ready\\n' > {shlex.quote(str(fifo))}
i=0
while [ ! -e {shlex.quote(str(done))} ] && [ -d {home} ] && [ "$i" -lt 60 ]; do
    sleep 0.25
    i=$((i+1))
done
''')
    launcher.chmod(0o700)
    app = 'com.googlecode.iterm2' if iterm else 'com.apple.Terminal'
    window = None
    terminal_pid = None
    try:
        if iterm:
            command = json.dumps(shlex.quote(str(launcher)))
            window = int(run('osascript', '-e', f'tell application id "{app}"',
                             '-e', f'set w to (create window with default profile command {command})',
                             '-e', 'return id of w', '-e', 'end tell'))
        else:
            if subprocess.run(['pgrep', '-x', 'Terminal'], capture_output=True).returncode == 0:
                raise RuntimeError('Terminal is already running; skipping to protect existing sessions')
            run('open', '-g', '-n', '-a', 'Terminal', '--env', f'HOME={root}', '--env',
                f'ZDOTDIR={root}', '--env', 'HISTFILE=/dev/null', launcher)
        if not select.select([fd], [], [], 10)[0] or os.read(fd, 16) != b'ready\n':
            raise TimeoutError('test command did not signal readiness')
        time.sleep(0.6)  # let the window server present the static frame
        if iterm and size:
            # iTerm2 may ask before displaying an inline file. Authorize only this
            # fixture, and never change the user's remembered policy.
            run('osascript', '-e', f'tell application id "{app}"',
                '-e', f'if (id of current window is not {window}) then error "wrong window"',
                '-e', f'if (contents of current session of window id {window} does not contain "RUSH FRAME") then error "not test"',
                '-e', 'end tell', '-e', 'tell application "System Events" to tell process "iTerm2"',
                '-e', 'if exists sheet 1 of window 1 then', '-e', 'tell sheet 1 of window 1',
                '-e', f'if (value of static text 1 is "ターミナル起動の表示を許可しますか?") and ((value of static text 2 contains "{size} byte") or (value of static text 2 contains "{size:,} byte")) and (value of checkbox 1 = 0) then click button "はい"',
                '-e', 'end tell', '-e', 'end if', '-e', 'end tell')
            time.sleep(0.55)
        matching = marked_window(marker)
        if window is None:
            if len(matching) != 1:
                raise RuntimeError('no unique test title; refusing capture')
            window = matching[0]
            terminal_pid = int(run('pgrep', '-x', 'Terminal'))
        if matching and matching != [window]:
            raise RuntimeError('window identity mismatch')
        shot = root / f'{marker}.png'
        run('screencapture', '-x', '-o', '-l', str(window), shot)
        if inspect is not None:
            return inspect(shot)
        text = run('tesseract', shot, 'stdout', '--psm', '6')
        if '96x48' not in text or 'FINISHED' not in text:
            text += '\n' + run('tesseract', shot, 'stdout', '--psm', '11')
        counts = colors(shot)
        print(app, 'pink/green pixels:', counts, 'PNG label:', 'PNG' in text,
              'dimensions:', '96x48' in text, 'end:', 'FINISHED' in text, flush=True)
        assert 'PNG' in text and '96x48' in text and 'FINISHED' in text, 'OCR could not verify all labels'
        assert min(counts)>500 if iterm else max(counts)<500
    finally:
        os.close(fd)
        # Avoid iTerm2's transient warning for a session that exits immediately.
        if iterm and case:
            time.sleep(6)
        done.touch()
        time.sleep(0.55)
        if iterm and window and case and marked_window(marker)==[window]:
            run('osascript', '-e', 'with timeout of 4 seconds', '-e', f'tell application id "{app}"',
                '-e', f'if exists window id {window} then', '-e', f'set w to window id {window}',
                '-e', f'if (name of w contains "{marker}") and (contents of current session of w contains "FINISHED") and (count of tabs of w is 1) and (count of sessions of current tab of w is 1) then close w',
                '-e', 'end if', '-e', 'end tell', '-e', 'end timeout')
            time.sleep(2)
        if terminal_pid and marked_window(marker)==[window]:
            run('osascript', '-e', f'tell application "System Events" to tell (first process whose unix id is {terminal_pid})',
                '-e', f'click (first button of (first window whose name contains "{marker}") whose subrole is "AXCloseButton")',
                '-e', 'end tell')
            time.sleep(0.3)
            if marked_window(marker):
                raise RuntimeError('test terminal did not close')
            # Only the separate Terminal process launched with our temporary HOME.
            if run('osascript', '-e', f'tell application "System Events" to tell (first process whose unix id is {terminal_pid}) to count windows') == '0':
                os.kill(terminal_pid, 15)


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-frame-') as home:
        root = Path(home)
        (root / 'blocks.png').write_bytes(png())
        (root / 'view.rush').write_text("echo RUSH FRAME\nimage test blocks.png\necho FINISHED\n")
        for iterm in [True, False]:
            verify(root, iterm)
    assert not root.exists()
