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


def static_check(home):
    root = Path(home)
    source = root/'report.rush'
    os.mkfifo(root/'fifo')
    prefix = 'printf started > marker\n'
    invalid = 'let r = true && printf done'
    expected = '2 行目: 式には単一のパイプラインが必要です'.encode()

    def inspect(text, code):
        source.write_text(text)
        p = subprocess.run([RUSH, '--check', source], cwd=root, env=dict(HOME=home, PATH='/usr/bin:/bin'),
                           capture_output=True, timeout=3)
        assert p.returncode == code and not (root/'marker').exists(), p
        return p.stderr + p.stdout

    assert expected in inspect(prefix + invalid, 2)
    assert '未判定'.encode() in inspect(prefix + 'missing $x *.absent @file:absent < fifo\nlet r = cat < fifo\nread', 0)
    for bad in ['let r = (cat', 'let r = spawn cat &', 'cat |', 'fn f {\ncat >\n}', "let x = 'abc"]:
        inspect(prefix + bad, 2)

    def check(fd, command, until):
        os.write(fd, (prefix + invalid).encode())
        until(expected)
        os.write(fd, b'\x03')
        until(b'\x1b[?2004l')
        until(b'%> ')
        assert not (root/'marker').exists()
    session(home, check)
    print('PASS: --check and live diagnostic match, no creation, expansion or FIFO wait')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-check-') as home:
        static_check(home)
    with tempfile.TemporaryDirectory(prefix='rush-automation-') as home:
        toggle(home)
