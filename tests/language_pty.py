"""Compare a real REPL session with script-file execution."""
from pathlib import Path
import os
import subprocess
import tempfile
from jobs_pty import session

pipeline = "printf '%s\\n' 'a b' 'c' | cat"
lines = [pipeline, 'let result = ' + pipeline,
         'fn show item {', "printf '<%s>\\n' $item", '}',
         'if result.status == 0 {', 'for row in result.lines() {',
         'show $row', '}', '}']


def repl(fd, command, until):
    assert 'a b\r\nc\r\n' in command(lines[0])
    command(lines[1])
    for i, line in enumerate(lines[2:], 2):
        if i == 4:
            command(line)
        elif i == len(lines)-1:
            assert '<a b>\r\n<c>\r\n' in command(line)
        else:
            command(line, False)
            until(b'... ')
    command('let bad = (printf bad).json()')
    assert 'recovered' in command('echo recovered')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-language-') as home:
        session(home, repl)
        script = Path(home)/'example.rush'
        script.write_text('\n'.join(lines))
        output = subprocess.run([Path('target/debug/rush').resolve(), script],
                                cwd=home, env=dict(os.environ, HOME=home),
                                capture_output=True, timeout=5, check=True)
        assert output.stdout == b'a b\nc\n<a b>\n<c>\n', output
        assert not output.stderr, output
    assert not Path(home).exists()
    print('PASS: same pipeline, let, function, if/for on PTY and in script')
