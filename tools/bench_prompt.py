"""Compare first display, key echo and next prompt in a clean release PTY."""
import errno
import fcntl
import os
from pathlib import Path
import signal
import statistics
import struct
import tempfile
import termios
from time import perf_counter_ns

from bench import PROMPT, timeout


def trial(binary, styled):
    with tempfile.TemporaryDirectory(prefix='rush-style-') as tmp:
        rc = Path(tmp, '.rushrc')
        rc.write_text('prompt starship\n' if styled else '')
        token = ('❯ ' if styled else PROMPT).encode()
        env = dict(HOME=tmp, TMPDIR=tmp, PATH='/usr/bin:/bin', LANG='en_US.UTF-8',
                   TERM='xterm-256color', NO_COLOR='1')
        start = perf_counter_ns()
        pid, fd = os.forkpty()
        if not pid:
            try:
                os.chdir(tmp)
                fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 80, 0, 0))
                os.execve(binary, [str(binary)], env)
            finally:
                os._exit(127)
        pending = b''

        def expect(marker):
            nonlocal pending
            while marker not in pending:
                chunk = os.read(fd, 4096)
                if not chunk:
                    raise EOFError(marker)
                pending += chunk
                if b'\x1b[6n' in pending:
                    os.write(fd, b'\x1b[1;1R')
                    pending = pending.replace(b'\x1b[6n', b'')
            pending = pending.partition(marker)[2]
            return perf_counter_ns()

        try:
            signal.alarm(5)
            first = expect(token) - start
            assert not termios.tcgetattr(fd)[3] & termios.ECHO
            start = perf_counter_ns()
            os.write(fd, b'/')
            echo = expect(b'/') - start
            os.write(fd, b"bin/echo 'RUSH_'DONE\r")
            output = expect(b'RUSH_DONE\r\n')
            next_prompt = expect(token) - output
            os.write(fd, b'exit 0\r')
            try:
                while os.read(fd, 4096):
                    pass
            except OSError as exc:
                if exc.errno != errno.EIO:
                    raise
            _, status = os.waitpid(pid, 0)
            pid = None
            assert not status, status
            return first, echo, next_prompt
        finally:
            signal.alarm(0)
            os.close(fd)
            if pid is not None:
                try:
                    os.kill(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                os.waitpid(pid, 0)


def main():
    signal.signal(signal.SIGALRM, timeout)
    binary = Path('target/release/rush').resolve(strict=True)
    results = {False: [], True: []}
    for i in range(32):
        for styled in (reversed(results) if i % 2 else results):
            sample = trial(binary, styled)
            if i:
                results[styled].append(sample)
    print('31 trials, median ms: startup key output-to-prompt (Git off, NO_COLOR)')
    for styled, samples in results.items():
        print('starship' if styled else 'default',
              *(f'{statistics.median(values) / 1e6:.4f}' for values in zip(*samples)))


if __name__ == '__main__':
    main()
