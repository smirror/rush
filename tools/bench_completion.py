"""Measure a unique cd completion among 3,000 similarly named regular files."""
import fcntl
import os
from pathlib import Path
import signal
import statistics
import struct
import tempfile
import termios
import time
from bench import timeout


def measure(home):
    for i in range(3000):
        (home / f'fixture-{i:04}').touch()
    (home / 'fixture-unique').mkdir()
    binary = Path('target/release/rush').resolve()
    pid, fd = os.forkpty()
    if not pid:
        try:
            os.chdir(home)
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 120, 0, 0))
            os.execve(binary, [binary], dict(HOME=str(home), TMPDIR=str(home), PATH='/bin',
                                             LANG='en_US.UTF-8', TERM='xterm-256color'))
        finally:
            os._exit(127)

    def wait(token):
        buf = b''
        while token not in buf:
            data = os.read(fd, 4096)
            if not data:
                raise EOFError(token)
            buf += data
            if b'\x1b[6n' in buf:
                os.write(fd, b'\x1b[1;1R')
                buf = buf.replace(b'\x1b[6n', b'')

    times = []
    try:
        signal.alarm(8)
        wait(b'%> ')
        for _ in range(16):
            os.write(fd, b'\x15cd fixture-')
            wait(b'fixture-')
            start = time.perf_counter_ns()
            os.write(fd, b'\t')
            wait(b'unique/')
            times.append((time.perf_counter_ns() - start) / 1e6)
    finally:
        signal.alarm(0)
        os.close(fd)
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        os.waitpid(pid, 0)
    q1, median, q3 = statistics.quantiles(times[1:], method='inclusive')
    print(f'cd fixture- → fixture-unique/  n=15 median={median:.4f} ms IQR={q3-q1:.4f} ms')


if __name__ == '__main__':
    signal.signal(signal.SIGALRM, timeout)
    with tempfile.TemporaryDirectory(prefix='rush-tab-') as directory:
        measure(Path(directory))
    assert not Path(directory).exists()
