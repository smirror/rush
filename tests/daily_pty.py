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
        assert 'two words' in command('rushenv RUSH_TEST')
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


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-daily-') as home:
        settings(home)
    assert not Path(home).exists()
