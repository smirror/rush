"""End-to-end editing and automation in disposable homes only."""
import os
from pathlib import Path
import subprocess
import tempfile
from jobs_pty import session, RUSH


def toggle(home):
    root = Path(home)
    key = '\x1bl'
    line = "printf '%s' 'a | b' 2>&1 > out"
    (root/'in').write_bytes(b'from file')

    def check(fd, command, until):
        os.write(fd, (line + key).encode())
        until(('let r = ' + line).encode())
        until(b'stdin=null, stdout/stderr ' + '各8 MiB'.encode())
        assert not (root/'out').exists()
        os.write(fd, key.encode())
        until(line.encode())
        assert not (root/'out').exists()
        command('')
        assert (root/'out').read_bytes() == b'a | b'
        command('cat < in | cat')
        os.write(fd, ('\x1b[A' + key).encode())
        until(b'let r = cat < in | cat')
        until(b'stdin=<file')
        command('')
        assert 'from file' in command('echo $r.text()')
        for expr in ['true && echo keep', 'false || echo keep']:
            assert 'keep' in command(expr + key)
        assert 'from file' in command('echo $r.text()')
    session(home, check)
    print('PASS: Alt-L toggle, history, stdin, redirect order, unsupported chains')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-automation-') as home:
        toggle(home)
