"""Compare a real REPL session with script-file execution."""
from pathlib import Path
import os
import subprocess
import sys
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


def interruptions(home):
    root = Path(home)
    (root / 'pause.py').write_text(
        "import os, signal\n"
        "signal.signal(signal.SIGINT, signal.SIG_DFL)\n"
        "with open('started', 'a') as f: f.write('one\\n')\n"
        "with open('/dev/tty', 'w') as tty: print('pause-ready', file=tty)\n"
        "os.execlp('sleep', 'sleep', '4')\n"
    )
    pause = f"env '{sys.executable}' pause.py"
    (root / 'drain.py').write_text(
        "import sys, signal\n"
        "signal.signal(signal.SIGINT, signal.SIG_IGN)\n"
        "with open('/dev/tty', 'w') as tty: print('drain-ready', file=tty)\n"
        "sys.stdin.read()\n"
    )

    def check(fd, command, until):
        def block(*lines):
            for line in lines:
                command(line, False)
                until(b'... ')

        command("let saved = 'same-session'")
        command("let items = printf 'a\\nb\\n'")
        for index, expression in enumerate([pause, pause + ' || touch fallback',
                                            pause + ' | cat', 'let saved = ' + pause], 1):
            block(f'fn run{index} {{', expression, 'touch after')
            command('}')
            if index == 1:
                command('run1', False)
            else:
                block('for item in items.lines() {', f'run{index}', 'touch looped')
                command('}', False)
            until(b'pause-ready\r\n')
            os.write(fd, b'\x03')
            assert '💀' in until(b'%> ').decode()
            assert not any((root / name).exists() for name in ['after', 'looped', 'fallback'])
            assert (root / 'started').read_text() == 'one\n' * index
            assert 'same-session' in command('echo $saved')

        # A successful last stage must not hide interruption of an earlier one.
        command(f"{pause} | env '{sys.executable}' drain.py && touch after", False)
        ready = {until(b'-ready\r\n')[-5:] for _ in range(2)}
        assert ready == {b'pause', b'drain'}, ready
        os.write(fd, b'\x03')
        assert '💀' in until(b'%> ').decode()
        assert not (root / 'after').exists()

        # A cancelled capture must not replace an existing variable.
        command('let saved = ' + pause, False)
        until(b'pause-ready\r\n')
        os.write(fd, b'\x03')
        assert '💀' in until(b'%> ').decode()
        assert 'same-session' in command('echo $saved')

        # A real exit(130) is not a SIGINT and must not suppress following commands.
        block('fn normal {', f"env '{sys.executable}' -c 'exit(130)'", 'echo continued')
        command('}')
        assert 'continued' in command('normal')

    session(home, check)
    print('PASS: Ctrl-C cancels the current function and loop, not the REPL or ordinary exit(130)')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-language-') as home:
        session(home, repl)
        interruptions(home)
        script = Path(home)/'example.rush'
        script.write_text('\n'.join(lines))
        output = subprocess.run([Path('target/debug/rush').resolve(), script],
                                cwd=home, env=dict(os.environ, HOME=home),
                                capture_output=True, timeout=5, check=True)
        assert output.stdout == b'a b\nc\n<a b>\n<c>\n', output
        assert not output.stderr, output
    assert not Path(home).exists()
    print('PASS: same pipeline, let, function, if/for on PTY and in script')
