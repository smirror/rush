"""Run after cargo build. Exercise editor history with isolated homes."""
import os
from pathlib import Path
import shlex
import tempfile
from unittest.mock import patch

import jobs_pty


def interrupt(fd, command, until):
    for line in ['if true {', 'touch cancelled-marker']:
        command(line, False)
        until(b'... ')
    os.write(fd, b'echo partial\necho unfinished')
    until(b'unfinished')
    os.write(fd, b'\x03')
    until(b'\x1b[?2004l')
    until(b'%> ')
    assert 'fresh-start' in command('echo fresh-start')


def private(home):
    root = Path(home)
    history = root / '.rush_history'
    saved = b'#V2\necho saved-secret\n'
    history.write_bytes(saved)
    before = history.stat()
    (root / '.rushrc').write_text("suggest on\nprompt 'custom%> ' 'oops%> '\n")
    launcher = root / 'private'
    launcher.write_text(f'#!/bin/sh\nexec {shlex.quote(str(jobs_pty.RUSH))} --no-history\n')
    launcher.chmod(0o700)

    def check(fd, command, until):
        assert 'current-secret' in command('echo current-secret')
        command('suggest on')
        for prefix in ['saved-', 'current-']:
            os.write(fd, f'echo {prefix}\x1b[C\r'.encode())
            frame = until(b'\x1b[?2004l')
            assert '未実行'.encode() in frame and '履歴 →'.encode() not in frame
            assert f'{prefix}\r\n'.encode() in until(b'custom%> ')
        # With an empty editor history Ctrl+R and Up are both no-ops.
        output = command('\x12\x1b[Aecho empty-search', include_interleaved=True)
        assert 'reverse-i-search' not in output and 'secret' not in output
        assert 'empty-search\r\n' in output
        record = command('timeline')
        assert '"echo"' in record and 'secret' not in record
        interrupt(fd, command, until)

    with patch.object(jobs_pty, 'RUSH', launcher):
        jobs_pty.session(home, check)
        after = history.stat()
        assert (before.st_ino, before.st_ctime_ns) == (after.st_ino, after.st_ctime_ns)
        assert history.read_bytes() == saved
        history.unlink()
        jobs_pty.session(home, lambda *_: None)
        assert not history.exists()
        os.mkfifo(history)  # An attempted history read would block startup.
        jobs_pty.session(home, lambda *_: None)
    assert not (root / 'cancelled-marker').exists()


def ordinary(home):
    root = Path(home)

    def check(fd, command, until):
        command('echo baseline')
        interrupt(fd, command, until)
        os.write(fd, b'\x12cancelled-marker')
        until(b'failed reverse-i-search')
        os.write(fd, b'\x07')
        command('if true {', False)
        until(b'... ')
        command('echo first\necho second', False)
        until(b'... ')
        assert 'first\r\nsecond' in command('}')
        os.write(fd, b'\x12echo first')
        until(b'echo second')
        os.write(fd, b'\x07')

    jobs_pty.session(home, check)
    text = (root / '.rush_history').read_text()
    assert 'cancelled' not in text and 'partial' not in text and 'unfinished' not in text
    assert text.count('if true {') == 1
    assert 'if true {\necho first\\necho second\n}\n' in text, text
    assert not (root / 'cancelled-marker').exists()


if __name__ == '__main__':
    for test in [private, ordinary]:
        with tempfile.TemporaryDirectory() as home:
            test(home)
        print(f'PASS: {test.__name__} editor history')
