"""Run after cargo build --bin rush. Check PTY bytes, not emulator pixels."""

import base64
import errno
import fcntl
import os
from pathlib import Path
import signal
import struct
import tempfile
import termios
import zlib


RUSH = Path(__file__).resolve().parents[1] / "target/debug/rush"
PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
)


def padded_png(size):
    text = b"tEXtNote\0" + b"x" * size
    chunk = struct.pack(">I", len(text) - 4) + text + struct.pack(">I", zlib.crc32(text))
    return PNG[:-12] + chunk + PNG[-12:]


def exercise(run, home, kitty, fd, iterm):
    # Capturing the left command alone would preserve the wrong row order.
    run("pin before printf 'beta\\nalpha\\n' | sort")
    run("pin after printf 'alpha\\ngamma\\n'")
    assert b"alpha\nbeta\n" in run("recall before")
    diff = run("compare before after")
    assert b"first difference at byte 6" in diff and b"beta" in diff and b"gamma" in diff, diff
    side = run('compare --side before after').decode()
    assert '│' in side and 'different' in side
    assert any('beta' in line and '≠' in line and 'gamma' in line for line in side.splitlines())
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 30, 0, 0))
    stacked = run('compare --side before after')
    assert b'[before]' in stacked and b'[after]' in stacked and b'first difference' in stacked
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 160, 0, 0))
    assert b'alpha\nbeta' in run('cat @file:before')
    run("pin words printf 'two words'")
    assert b"words: 9 bytes" in run("pins")
    assert b"<two words>\n" in run("printf '<%s>\\n' @words")
    assert b"<@words>\n" in run("printf '<%s>\\n' '@words'")
    run("unpin words")
    run("recall words", ok=False)

    # Only the view may truncate data. An embedded erase-screen must not execute.
    data = b"\x1b[2J" + b"x" * 500 + b"\nrow\n" * 30
    (home / "log").write_bytes(data)
    run("pin log cat log")
    (home / "changed").write_bytes(data + b"end")
    run("pin changed cat changed")
    diff = run("compare log changed")
    assert f"first difference at byte {len(data)}".encode() in diff and b"end" in diff, diff
    assert len(diff) < 500, diff
    view = run("recall log")
    assert b"[2J" in view and b"\x1b" not in view and b"x" * 121 not in view, view
    assert "…".encode() in view and len(view.splitlines()) <= 15, view
    run("cmp log @file:log")

    (home / "icon file.png").write_bytes(PNG)
    encoded = base64.b64encode(PNG).decode()
    pasted = run(f"image clip --base64 \x1b[200~{encoded}\x1b[201~")
    loaded = run("image disk 'icon file.png'")
    for output in (pasted, loaded, run("recall disk")):
        assert b"PNG 1x1" in output and b"68 bytes" in output, output
        if kitty:
            assert b"\x1b_Ga=T,f=100," in output and b"q=2,m=0;" + encoded.encode() + b"\x1b\\" in output, output
        elif iterm:
            assert b'\x1b]1337;File=inline=1;' in output and b':' + encoded.encode() + b'\x07' in output
        else:
            assert b"\x1b" not in output and encoded.encode() not in output, output
    for pct, cols in [(50, 8), (150, 24)]:
        output = run(f'view disk {pct}')
        if iterm:
            assert f'width={cols};'.encode() in output
        elif kitty:
            assert f'c={cols},'.encode() in output
        else:
            assert b'[text only]' in output and b'\x1b' not in output
    side = run('view --side disk clip')
    if kitty or iterm:
        assert b'disk: 1x1 | clip: 1x1' in side
    else:
        assert side.count(b'PNG 1x1') == 2 and b'L: disk' in side and b'R: clip' in side
    assert (b'[text only]' in side) == (not kitty and not iterm)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 30, 0, 0))
    narrow = run('view --side disk clip')
    assert b'[text only]' in narrow and b'R: clip' in narrow and b'\x1b' not in narrow
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 160, 0, 0))
    run('view disk 201', ok=False)
    run('view --side disk log', ok=False)
    run("image disk --base64 !!!", ok=False)
    run("image disk log", ok=False)
    assert b"identical" in run("compare clip disk")
    run("cmp 'icon file.png' @file:clip")

    if kitty:
        png = padded_png(4096)
        (home / "multi.png").write_bytes(png)
        output = run("image multi multi.png")
        encoded = base64.b64encode(png)
        assert b"m=1;" + encoded[:4096] + b"\x1b\\\x1b_Gq=2,m=0;" + encoded[4096:] + b"\x1b\\" in output
        (home / "big.png").write_bytes(padded_png(256 * 1024))
        output = run("image big big.png")
        assert b"PNG 1x1" in output and b"\x1b_G" not in output


def session(home, term):
    env = dict(HOME=str(home), TMPDIR=str(home), LANG="en_US.UTF-8", PATH="/usr/bin:/bin", TERM=term)
    if term == 'iterm':
        env.update(TERM='xterm-256color', TERM_PROGRAM='iTerm.app')
    pid, fd = os.forkpty()
    if not pid:
        try:
            os.chdir(home)
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 160, 0, 0))
            os.execve(RUSH, [str(RUSH)], env)
        finally:
            os._exit(127)

    def prompt():
        data = b""
        # Wait for the next readline, not a redraw of the line being edited.
        while b"%> " not in data.partition(b"\x1b[?2004h")[2]:
            chunk = os.read(fd, 8192)
            assert chunk, data
            data += chunk
            if b"\x1b[6n" in data:
                os.write(fd, b"\x1b[1;1R")
                data = data.replace(b"\x1b[6n", b"")
        for control in (b"\x1b[2J", b"\x1b[3J", b"\x1b[?1049h"):
            assert control not in data, data
        before, _, after = data.partition(b"\x1b[?2004h")
        return before, after

    def run(command, ok=True):
        os.write(fd, command.encode() + b"\r")
        before, after = prompt()
        # Exclude editor echoes and hints from the command's output.
        _, off, output = before.partition(b"\x1b[?2004l")
        status = "🙂" if ok else "💀"
        assert off and status.encode() in after, (command, output, after)
        return output.replace(b"\r\n", b"\n")

    try:
        signal.alarm(15)
        prompt()
        exercise(run, home, term == "xterm-kitty", fd, term == 'iterm')
        os.write(fd, b"exit\r")
        try:
            while os.read(fd, 4096):
                pass
        except OSError as e:
            if e.errno != errno.EIO:  # Linux PTY EOF
                raise
        _, status = os.waitpid(pid, 0)
        pid = None
        assert status == 0, status
    finally:
        signal.alarm(0)
        os.close(fd)
        if pid is not None:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)


def timeout(signum, frame):
    raise TimeoutError("rush PTY session timed out")


if __name__ == "__main__":
    signal.signal(signal.SIGALRM, timeout)
    for term in ("xterm-256color", "xterm-kitty", "iterm"):
        tmp = tempfile.TemporaryDirectory(prefix="rush-workspace-")
        try:
            with tmp as directory:
                session(Path(directory), term)
        finally:
            assert not Path(tmp.name).exists()
        print(f"workspace: {term} OK")
