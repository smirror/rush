"""Daily shell operations in isolated, short-lived sessions."""
from pathlib import Path
import os
import subprocess
import tempfile
from jobs_pty import RUSH, session


def settings(home):
    root = Path(home)
    tools = root / 'my tools'
    tools.mkdir()
    (tools / 'rushenv').symlink_to('/usr/bin/printenv')
    (root / '.rushrc').write_text(
        "# invalid directives must not run or prevent later settings\n"
        "touch bad\nalias broken='echo fail > bad'\n"
        "alias la='ls -a'\nexport RUSH_TEST='two words'\n"
        f"path prepend '{tools}'\n"
    )
    (root / '.hidden').touch()

    def check(fd, command, until):
        assert '.hidden' in command('la . | grep hidden')
        assert 'two words' in command('rushen\t RUSH_TEST')
        assert 'two words' in command('echo $env.RUSH_TEST')
        command("export RUSH_TEST 'new data'")
        command('let result = rushenv RUSH_TEST | cat')
        command('let line = result.text()')
        assert 'new data' in command('echo $line')
        command('unset RUSH_TEST')
        assert 'absent' in command('rushenv RUSH_TEST || echo absent')
        command('export PATH=/bin:/usr/bin')
        assert 'gone' in command('rushenv PATH || echo gone')
        command("alias report printf '<%s>'")
        assert '<a b>' in command("report 'a b'")
        command('unalias la')
        assert 'removed' in command('la || echo removed')
        assert not (root / 'bad').exists()

    for _ in range(2):
        session(home, check)
    script = root / 'check.rush'
    script.write_text('printenv RUSH_TEST || echo isolated\n')
    result = subprocess.run([RUSH, script], cwd=root, env={'HOME': home, 'PATH': '/bin:/usr/bin'},
                            capture_output=True, check=True, timeout=5)
    assert result.stdout == b'isolated\n'
    print('PASS: rc recovery, aliases on restart, export/unset, PATH, captured child and script isolation')


def daily(home):
    root = Path(home)
    (root / 'src').mkdir()
    for name in ['a.rs', 'b c.rs', '.hidden.rs', 'src/inside.rs', 'data set.txt']:
        (root / name).write_text('file-ok')
    (root / 'foo|touch bad').write_text('arg-ok')
    (root / 'noexec').write_text('no')
    exe = root / 'rushunique'
    exe.write_text('#!/bin/sh\necho found-unique\n')
    exe.chmod(0o700)
    (root / '.rushrc').write_text(f"path prepend '{root.resolve()}'\n")

    def check(fd, command, until):
        assert 'found-unique' in command('rushuniq\t')
        assert 'file-ok' in command('cat data\t')
        assert 'file-ok' in command('cat src/in\t')
        assert 'arg-ok' in command('cat foo\t')
        assert not (root / 'bad').exists()
        out = command("printf '<%s>' *.rs src/*.rs")
        assert '<a.rs><b c.rs><src/inside.rs>' in out and '.hidden' not in out, out[-200:]
        assert '*.rs *.rs' in command("echo '*.rs' \\*.rs")
        assert '一致するファイル' in command('touch bad-none*.abc')
        assert not (root / 'bad-none*.abc').exists()
        assert 'alias la' in command('la')
        assert 'PATH' in command('rush-no-such-exe')
        assert '権限' in command('./noexec')
        command('cd sr\t')
        assert '/src' in command('pwd')
    session(home, check)
    print('PASS: PATH, directory and escaped file Tab; glob, quoting, no match and command diagnostics')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-daily-') as home:
        settings(home)
        daily(home)
    assert not Path(home).exists()
