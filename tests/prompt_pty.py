"""Exercise the optional two-line prompt through the actual line editor."""
import fcntl
import os
import shlex
from pathlib import Path
import struct
import subprocess as sp
import tempfile
import termios
from unittest.mock import patch

from jobs_pty import RUSH, session


MARK = '❯ '.encode()


def exercise(home):
    root = Path(home)
    repo = root / 'demo'
    repo.mkdir()
    sub = repo / 'dir' / '日本語' / 'src'
    sub.mkdir(parents=True)
    (repo / 'Cargo.toml').write_text('[package]\nname="demo"\nversion="0.2.0"\n'
                                   'rust-version="1.68"\n[dependencies]\nexample="9.9.9"\n')
    # Neither a project-supplied command nor a rustup proxy is a safe probe.
    tools = root / 'bin'
    tools.mkdir()
    for name in ('rustc', 'cargo', 'rustup'):
        binary = tools / name
        binary.write_text('#!/bin/sh\ntouch "$HOME/probe-ran"\nexit 1\n')
        binary.chmod(0o755)
    env = dict(HOME=home, PATH='/usr/bin:/bin', GIT_CONFIG_NOSYSTEM='1',
               GIT_AUTHOR_NAME='Test', GIT_COMMITTER_NAME='Test',
               GIT_AUTHOR_EMAIL='test@example.invalid', GIT_COMMITTER_EMAIL='test@example.invalid')

    def git(*args):
        sp.run(['/usr/bin/git', *args], cwd=repo, env=env, check=True)

    git('init', '-q', '-b', 'topic-test')
    git('add', 'Cargo.toml')
    git('commit', '-qm', 'fixture')

    def check(fd, command, until):
        def enter(line):
            command(line, False)
            data = until(MARK).decode()
            assert '\x1b[0m' not in data, repr(data)
            return data

        first = enter('prompt starship')
        assert '~' in first and '🦀' not in first, first
        out = enter('cd demo')
        assert 'demo' in out and 'topic-test' not in out, out
        assert '📦 v0.2.0' in out and '🦀' not in out and '9.9.9' not in out, out
        assert '! ' in enter('false')
        rustup = root / 'no-toolchains'
        tool = rustup / 'toolchains' / 'stable-test'
        (tool / 'lib/rustlib').mkdir(parents=True)
        (tool / 'bin').mkdir()
        selected = tool / 'bin/rustc'
        selected.write_text('#!/bin/sh\ntouch "$HOME/probe-ran"\n')
        selected.chmod(0o755)
        (rustup / 'settings.toml').write_text('default_toolchain = "stable-test"\n')
        (tool / 'lib/rustlib/multirust-channel-manifest.toml').write_text(
            '[pkg.rustc]\nversion = "1.101.0 (sample)"\n')
        assert '🦀' not in enter('true')  # Unrelated rustc shadows this toolchain.
        (tools / 'rustc').unlink()
        (tools / 'rustc').symlink_to(selected)
        assert ('via 🦀 v1.101.0' in enter('true')) == os.access(selected, os.X_OK)
        clean = enter('gitprompt on')
        assert clean.count('topic-test') == 1 and '[topic-test' not in clean, clean
        git('config', 'core.fileMode', 'false')
        (repo / 'Cargo.toml').chmod(0o755)
        assert 'topic-test' in (mode := enter('true')) and '[!]' not in mode, mode
        (repo / 'new').touch()
        dirty = enter('true')
        assert 'topic-test' in dirty and '[?]' in dirty, dirty
        # A previous prompt repaint must not include a newly observed Git state.
        (repo / 'new').unlink()
        os.write(fd, b'echo draft')
        until(b'draft')
        os.write(fd, b'\x03')
        until(MARK)
        assert 'dir/日本語/src' in enter('cd dir/日本語/src')
        assert 'topic-test' not in enter('gitprompt off')
        marker = shlex.quote(str(root / 'probe-ran'))
        git('config', 'filter.example.clean', f'touch {marker}; cat')
        (repo / '.gitattributes').write_text('Cargo.toml filter=example\n')
        with (repo / 'Cargo.toml').open('a') as cargo:
            cargo.write('\n# changed content\n')
        assert 'topic-test' not in enter('gitprompt on')
        assert not (root / 'probe-ran').exists()
        enter('gitprompt off')
        enter('cd ../../..')
        assert 'Cargo.toml' in enter('echo Car\t')
        assert 'history-ok' in enter('echo history-ok')
        assert 'history-ok' in enter('\x1b[A')
        command('if true {', False)
        until(b'... ')
        os.write(fd, b'\x03')
        until(MARK)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 14, 0, 0))
        long = 'q' * 170
        out = enter('echo ' + long)
        assert long in out, out
        assert '📦' not in out, out
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 110, 0, 0))
        assert 'fixed' in command("prompt 'fixed%> ' 'bad%> '")
        (root / '.rushrc').write_text('prompt starship\n')
        assert '📦 v0.2.0' in enter('reload')
        manifest = repo / 'Cargo.toml'
        manifest.unlink()
        os.mkfifo(manifest)
        assert '📦' not in enter('true')
        manifest.unlink()
        manifest.write_text('[package]\nversion="0.1.0\x1b[31m"\n')
        assert '📦' not in enter('true')
        assert 'rush' in command('prompt reset')
        assert not (root / 'probe-ran').exists()

    with patch.dict(os.environ, {'NO_COLOR': '1', 'PATH': f'{tools}:/usr/bin:/bin',
                                 'RUSTUP_HOME': str(root / 'no-toolchains'),
                                 'RUSTUP_TOOLCHAIN': 'stable-test'}):
        session(home, check)

    script = root / 'echo.rush'
    script.write_text('printf script-only\n')
    for args, stdin, expected in [([script], b'', b'script-only'),
                                  ([], b'printf piped\n', b'piped'),
                                  (['--check', script], b'', '構文 OK'.encode())]:
        r = sp.run([RUSH, *args], input=stdin, cwd=repo, env=env,
                   capture_output=True, timeout=5, check=True)
        assert r.stdout.startswith(expected) and MARK not in r.stdout + r.stderr, r
    print('PASS: optional prompt, Git, package, editing, resize, reload and noninteractive mode')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-prompt-') as tmp:
        physical = Path(tmp, 'physical')
        physical.mkdir()
        # Force different logical and physical HOME spellings on both OSes.
        logical = Path(tmp, 'logical')
        logical.symlink_to(physical, target_is_directory=True)
        exercise(str(logical))
