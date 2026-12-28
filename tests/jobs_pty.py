"""Run after cargo build. Exercise kernel job control on a controlling terminal."""
import errno
import fcntl
import os
from pathlib import Path
import re
import select
import signal
import struct
import sys
import tempfile
import termios
import time


def session(home, check):
    binary = Path('target/debug/rush').resolve()
    pid, fd = os.forkpty()
    if not pid:
        os.chdir(home)
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 32, 120, 0, 0))
        os.execve(binary, ['rush'], dict(os.environ, TERM='xterm-256color', HOME=home))
    pending = b''

    def until(token):
        nonlocal pending
        deadline = time.monotonic() + 5
        while token not in pending:
            remaining = deadline - time.monotonic()
            assert remaining > 0 and select.select([fd], [], [], remaining)[0], pending
            chunk = os.read(fd, 4096)
            assert chunk, pending
            pending += chunk
            if b'\x1b[6n' in pending:
                os.write(fd, b'\x1b[1;1R')
                pending = pending.replace(b'\x1b[6n', b'')
        data, _, pending = pending.partition(token)
        return data

    def command(line, prompt=True):
        os.write(fd, line.encode() + b'\r')
        until(b'\r\n')  # discard redraws of the input line
        if prompt:
            return until(b'%> ').decode()

    try:
        until(b'%> ')
        check(fd, command, until)
        command('exit 0', False)
        try:
            while select.select([fd], [], [], 5)[0]:
                if not os.read(fd, 4096):
                    break
            else:
                raise TimeoutError('exit')
        except OSError as error:
            if error.errno != errno.EIO:
                raise
        _, status = os.waitpid(pid, 0)
        pid = None
        assert status == 0
    finally:
        os.close(fd)
        if pid is not None:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)


def jobs(fd, command, until):
    # Check that a background job can be waited for after the prompt returns.
    out = command('sleep 0.1 &')
    child = int(re.search(r'\[1\] (\d+)', out)[1])
    assert 'sleep 0.1' in command('jobs')
    command('wait 1')
    assert 'sleep' not in command('jobs')
    try:
        os.kill(child, 0)
    except ProcessLookupError:
        pass
    else:
        raise AssertionError('unreaped child')

    # A terminal reader may fail with EINTR on macOS when resumed in the
    # background. Use a non-reading process, and signal readiness via the pipe.
    command(f"'{sys.executable}' -u worker.py | cat", False)
    until(b'terminal-ready\r\n')
    os.write(fd, b'\x1a')
    until(b'%> ')
    assert '[2] Stopped' in command('jobs')
    if 'resumed' not in command('bg 2'):
        until(b'resumed\r\n')
    assert '[2] Running' in command('jobs')
    command('fg %2', False)
    until(b'resumed\r\n')
    os.write(fd, b'\x03')
    until(b'%> ')
    assert 'cat' not in command('jobs')
    assert 'alive' in command('echo alive')
    print('PASS: & jobs wait reaping, Ctrl-Z bg fg Ctrl-C and terminal recovery')


def fifos(fd, command, until):
    # No writer exists until after the prompt returns. Each read has a deadline.
    assert '[1]' in command('cat < fifo > result &')
    command('printf background > fifo')
    command('wait 1')
    assert 'background' in command('cat result')
    command('let reader = spawn cat < fifo')
    command('printf async > fifo')
    command('let data = await reader')
    command('let text = data.text()')
    assert 'async' in command('echo $text')
    command('let blocked = spawn cat < fifo')
    command('let stopped = cancel blocked')
    assert '137' in command('echo $stopped.status')
    command('let writer = spawn printf output > fifo')
    assert 'output' in command('cat < fifo')
    command('await writer')
    print('PASS: FIFO reader &, spawn input/output, wait, cancel and prompt recovery')


def readers(fd, command, until):
    # Fail if the very first user-space action sees a background process group.
    for number, suffix in enumerate(['', ' | cat | cat'], 1):
        command(f"'{sys.executable}' -u reader.py{suffix}", False)
        until(b'foreground-ready\r\n')
        os.write(fd, b'first\r')
        until(b'read:first\r\n')
        os.write(fd, b'\x1a')
        until(b'%> ')
        assert f'[{number}] Stopped' in command('jobs')
        command(f'fg {number}', False)
        until(b'reading-again\r\n')
        os.write(fd, b'second\r')
        until(b'read:second\r\n')
        os.write(fd, b'\x04')
        until(b'%> ')
        assert 'reader.py' not in command('jobs')
        assert 'after-reader' in command('echo after-reader')
    print('PASS: foreground stdin before/after Ctrl-Z and fg, single and three stages')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-jobs-') as home:
        (Path(home) / 'worker.py').write_text(
            "import signal\nsignal.signal(signal.SIGCONT, lambda *_: print('resumed'))\n"
            "print('terminal-ready')\nwhile True: signal.pause()\n"
        )
        session(home, jobs)
        (Path(home) / 'reader.py').write_text(
            "import os, signal, sys\n"
            "assert os.tcgetpgrp(0) == os.getpgrp()\n"
            "signal.signal(signal.SIGCONT, lambda *_: print('reading-again'))\n"
            "print('foreground-ready')\n"
            "for line in sys.stdin: print('read:' + line.strip())\n"
        )
        session(home, readers)
        os.mkfifo(Path(home)/'fifo')
        session(home, fifos)
    assert not Path(home).exists()
