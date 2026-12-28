"""Phase 9: only isolated interactive settings, history and repositories."""
import os
from pathlib import Path
import tempfile
from jobs_pty import session


def search(home):
    root = Path(home)
    (root / '.rush_history').write_text('#V2\necho token-older\necho token-newer\ntouch marker\n')
    (root / 'Winter Sun | Moon').write_text('matched-file\n')
    (root / '.rushrc').write_text("alias printunique='echo alias-ok'\n")

    def check(fd, command, until):
        os.write(fd, b'\x12mark')
        until(b'touch marker')
        assert not (root / 'marker').exists()
        os.write(fd, b'\x07\x12absent-xyz')
        until(b'failed reverse-i-search')
        os.write(fd, b'\x07\x12token-')
        until(b'echo token-newer')
        os.write(fd, b'\x12')
        until(b'echo token-older')
        assert 'token-older' in command('\x05')
        assert not (root / 'marker').exists()
        assert 'matched-file' in command('cat ,wsm\t')
        assert 'alias-ok' in command(',prtuq\t')
        assert ',wsm' in command("echo ',wsm'")
        assert ',missing' in command('echo ,missing\t')
    session(home, check)
    print('PASS: Ctrl+R matches, next, cancel, miss and accept; fuzzy file and alias Tab')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-editor-') as home:
        search(home)
