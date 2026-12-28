"""Phase 9: only isolated interactive settings, history and repositories."""
import os
from pathlib import Path
import tempfile
import subprocess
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


def navigation(home):
    root = Path(home)
    repo = root / 'repo'
    repo.mkdir()
    (root / 'gone').mkdir()
    (root / '.rushrc').write_text("prompt 'okay%> ' 'oops%> '\n")
    env = dict(HOME=home, GIT_CONFIG_NOSYSTEM='1', PATH='/usr/bin:/bin')
    subprocess.run(['/usr/bin/git', 'init', '-q', '-b', 'topic'], cwd=repo, env=env, check=True)

    def check(fd, command, until):
        assert '[topic' not in command('gitprompt on')
        assert '[topic] okay' in command('cd repo')
        (repo / 'dirty').touch()
        os.write(fd, b'echo draft')
        assert b'[topic*]' not in until(b'draft')
        assert '[topic*] okay' in command('')
        assert '[topic' not in command('jump 1')
        assert 'repo' in command('dirs')
        assert '[topic*]' in command('jump repo')
        assert '[topic' not in command('gitprompt off')
        command('cd ../gone')
        command('cd ..')
        (root / 'gone').rmdir()
        assert 'oops' in command('jump 1')
        assert 'gone' in command('dirs')
        assert str(root.resolve()) in command('pwd')
        assert 'oops' in command('jump 0')
    session(home, check)
    print('PASS: Git branch, dirty, outside, prompt coexistence; jump and missing directory')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-editor-') as home:
        search(home)
    with tempfile.TemporaryDirectory(prefix='rush-nav-') as home:
        navigation(home)
