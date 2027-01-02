"""Verify the lifetime of private groups without touching the invoking terminal."""
import errno
import fcntl
import os
from pathlib import Path
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time

from jobs_pty import RUSH
from signals_pty import exited, wait_until


# Wait for a file instead of racing the shell against a fixed sleep. All workers
# expire on their own even if a test assertion interrupts the parent.
WORKER = '''import os, signal, sys, time
from pathlib import Path
name = sys.argv[1]
def expired(*_):
    Path(name + '.expired').touch()
    os._exit(1)
signal.signal(signal.SIGALRM, expired)
signal.alarm(30)
if name == 'plain':
    def hung_up(*_):
        Path('plain.hup').touch()
        os._exit(0)
    signal.signal(signal.SIGHUP, hung_up)
elif name == 'stream':
    signal.signal(signal.SIGHUP, signal.SIG_IGN)
else:
    assert signal.getsignal(signal.SIGHUP) == signal.SIG_IGN
    signal.raise_signal(signal.SIGHUP)  # Must reach ready despite SIGHUP.
ready = Path(name + '.tmp')
ready.write_text(f'{os.getpid()} {os.getpgrp()}')
ready.rename(name + '.ready')
while not Path('release').exists():
    time.sleep(.01)
Path(name + '.done').touch()
'''


def trial(root, mode):
    (root / 'worker.py').write_text(WORKER)
    (root / 'python').symlink_to(sys.executable)
    pid, fd = os.forkpty()
    if not pid:
        try:
            os.chdir(root)
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 30, 100, 0, 0))
            env = dict(HOME=str(root), TMPDIR=str(root), TMP=str(root), TEMP=str(root),
                       TERM='xterm-256color', LANG='en_US.UTF-8', PATH='/usr/bin:/bin')
            # A test runner started with nohup ignores SIGHUP across exec.
            # Model a regular terminal owner, not an already detached parent.
            signal.signal(signal.SIGHUP, signal.SIG_DFL)
            os.execve(RUSH, ['rush'], env)
        finally:
            os._exit(127)

    def prompt(after_line=False, token=b'%> '):
        deadline = time.monotonic() + 5
        data = b''
        # Ignore repaints of the old prompt until the editor leaves paste mode.
        while token not in (data.partition(b'\x1b[?2004l')[2] if after_line else data):
            remaining = deadline - time.monotonic()
            assert remaining > 0 and select.select([fd], [], [], remaining)[0], data[-300:]
            chunk = os.read(fd, 4096)
            assert chunk, data[-300:]
            data += chunk

    groups = {}
    try:
        prompt()
        worker = './python -B worker.py'
        commands = {
            'plain': f'{worker} plain > plain.log 2>&1 &',
            'ignored': f'nohup {worker} ignored > ignored.log 2>&1 &',
            'capture': f'let pending = spawn nohup {worker} capture',
        }
        if mode == 'kill-stream':
            commands['stream'] = f'for row in stream lines env {worker} stream {{\n    echo $row\n}}'
        for name, command in commands.items():
            *block, last = command.splitlines()
            for line in block:
                os.write(fd, line.encode() + b'\r')
                prompt(True, b'... ')
            os.write(fd, last.encode() + b'\r')
            # The stream blocks in the producer, so only drain the submission.
            # macOS may wait for the master to drain before restoring tty modes.
            prompt(True, b'\r\n' if name == 'stream' else b'%> ')
            ready = root / f'{name}.ready'
            try:
                wait_until(ready.exists)
            except AssertionError:
                data = b''
                while select.select([fd], [], [], .01)[0] and len(data) < 32768:
                    chunk = os.read(fd, 8192)
                    if not chunk:
                        break
                    data += chunk
                raise AssertionError((mode, name, data[-480:].decode(errors='replace'))) from None
            child, guard = map(int, ready.read_text().split())
            assert child != guard and os.getpgid(child) == guard
            assert os.getsid(child) == os.getsid(guard) == pid
            assert guard not in (pid, os.getpgrp())
            groups[name] = child, guard
        assert len({guard for _, guard in groups.values()}) == len(groups)
        assert os.getsid(pid) == os.getpgid(pid) == pid
        if mode in ('exit', 'eof'):
            os.write(fd, b'exit 0\r' if mode == 'exit' else b'\x04')
        elif mode == 'disconnect':
            os.close(fd)  # A real controlling terminal hangup, not a simulated signal.
            fd = None
        else:
            os.kill(pid, signal.SIGHUP if mode == 'hup' else signal.SIGKILL)

        deadline = time.monotonic() + 6
        while True:
            done, status = os.waitpid(pid, os.WNOHANG)
            if done:
                pid = None
                break
            assert time.monotonic() < deadline, mode
            if fd is None:
                time.sleep(.01)
            elif select.select([fd], [], [], .02)[0]:
                try:
                    os.read(fd, 4096)  # Drain output while waiting on macOS.
                except OSError as exc:
                    if exc.errno != errno.EIO:
                        raise

        graceful = mode in ('exit', 'eof')
        if graceful:
            assert os.waitstatus_to_exitcode(status) == 0
        else:
            assert os.WIFSIGNALED(status), (mode, status)
        for name, (child, guard) in groups.items():
            wait_until(lambda: exited(guard))
            if name != 'ignored' or not graceful:
                wait_until(lambda: exited(child))
        if graceful:
            # The normal-exit contract is delivery of HUP, not detachment.
            assert (root / 'plain.hup').exists(), mode
        ignored = groups['ignored'][0]
        survived = not exited(ignored)
        # Only the explicitly HUP-ignoring worker in this controlled fixture
        # should survive a regular interactive owner's normal exit.
        assert survived == graceful, mode
        (root / 'release').touch()
        wait_until(lambda: exited(ignored))
        assert not list(root.glob('*.expired')), mode
        actual = sorted(p.name for p in root.glob('*.done'))
        assert actual == (['ignored.done'] if survived else []), (mode, actual)
        if graceful:
            print(f'{mode}: nohup worker alive after owner exit: {survived}')
    finally:
        if fd is not None:
            os.close(fd)
        if pid is not None:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)
        (root / 'release').touch(exist_ok=True)


if __name__ == '__main__':
    # The shell must not signal a process in a different session.
    with subprocess.Popen(['/bin/cat'], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          start_new_session=True) as unrelated:
        for mode in ['exit', 'eof', 'disconnect', 'hup', 'kill', 'kill-stream']:
            with tempfile.TemporaryDirectory() as tmp:
                trial(Path(tmp), mode)
            assert unrelated.poll() is None
            print(f'PASS: job lifetime {mode}', flush=True)
        assert unrelated.communicate(b'still here', timeout=5)[0] == b'still here'
