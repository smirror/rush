"""End-to-end editing and automation in disposable homes only."""
import os
from pathlib import Path
import subprocess
import tempfile
from jobs_pty import session, RUSH


def parity(home):
    # The editor and script should need exactly the same pipeline text.
    payload = b'[{"name":"two words"}]\n'
    pipe = "./producer 'two words' '' '-e' '*' '@name' | cat"
    program = '\n'.join(['let r = ' + pipe, 'pin-from rows r.stdout',
                         'table rows json', 'cat @file:rows > actual',
                         'for row in r.json() {', "printf '<%s>\\n' $row.name", '}',
                         'echo $r.status > status'])
    for mode in ['script', 'editor']:
        root = Path(home)/mode
        root.mkdir()
        tool = root/'producer'
        tool.write_text("#!/bin/sh\necho once >> count\nprintf '%s\\0' \"$@\" > args\ncat input\n")
        tool.chmod(0o700)
        (root/'input').write_bytes(payload)
        if mode == 'script':
            (root/'example.rush').write_text(program)
            data = subprocess.check_output([RUSH, 'example.rush'], cwd=root, env=dict(HOME=str(root), PATH='/usr/bin:/bin'), timeout=5)
            assert b'name\ntwo words\n<two words>\n' in data, data
        else:
            def check(fd, command, until):
                output = command(program).replace('\r', '')
                assert 'name\ntwo words\n<two words>\n' in output, repr(output[-140:])
            session(str(root), check)
        for name, expected in [('count', b'once\n'), ('args', b'two words\0\0-e\0*\0@name\0'),
                               ('actual', payload), ('status', b'0\n')]:
            assert (root/name).read_bytes() == expected, (mode, name)
    print('PASS: identical script and editor pipeline, argv, JSON, bytes, status and single launch')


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

        # One write, not bracketed paste. Check the final preview, redraw
        # volume, and a separately typed key before committing the edit.
        dest = root/'burst.txt'
        payload = 'ab' * 255 + '終'
        os.write(fd, ("printf '%s' '" + payload + "' >burst.tx").encode())
        frame = until('> "burst.tx"'.encode())
        assert len(frame) < 32768, len(frame)
        os.write(fd, b't')
        until('> "burst.txt"'.encode())
        assert not dest.exists()
        command('')
        assert dest.read_bytes() == payload.encode()
        # Backspace and Ctrl-U in the same input block must not be swallowed.
        command('echo ignored >discarded\x15printf abcd\x7fZ >changed')
        assert not (root/'discarded').exists()
        assert (root/'changed').read_bytes() == b'abcZ'
        print('PASS: bounded burst redraw, UTF-8, single key, Ctrl-U, backspace, deferred redirect')
    session(home, check)
    print('PASS: Alt-L toggle, history, stdin, redirect order, unsupported chains')


def typed(home):
    root = Path(home)
    for name in ['record_collision', 'job_collision', '9file', 'unknown.text', 'r.duration']:
        (root/name).touch()

    def check(fd, command, until):
        def edit(line, expected, suffix=''):
            # Redraw after a no-match bell; incremental echo can split the token.
            os.write(fd, (line + ('\x0c' if line.endswith('Z') else '')).encode())
            data = until(expected.encode())
            assert b'PRIVATE-BODY' not in data
            return command(suffix)
        command('true')
        assert 'true' in edit('flow \t','flow 1')
        command("pin records printf '[1,2]'")
        assert 'value' in edit('echo one\ntable rec\t','table records',' json')
        command('unpin records')
        edit('table rec\tZ','table recZ')
        command('let job = spawn printf PRIVATE-BODY')
        edit('let r = await jo\t','await job')
        edit('await jo\tZ','await joZ')
        edit('let n = r.dur\t','let n = r.duration')
        edit('let t = r.tex\t','let t = r.text()')
        assert 'PRIVATE-BODY' in command('echo $t')
        edit('let x = unknown.tex\tZ','let x = unknown.texZ')
        edit("let x = 'r.tex\tZ", "let x = 'r.texZ", "'")
        command("let r = 'not output'")
        edit('let x = r.dur\tZ','let x = r.durZ')
    session(home, check)
    print('PASS: typed Tab uses names only, handles collisions, removal, wait and reassignment')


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
    assert '2 行目'.encode() in inspect(prefix + 'let 3bad = true', 2)
    assert '未判定'.encode() in inspect(prefix + 'missing $x *.absent @file:absent < fifo\nlet r = cat < fifo\nread', 0)
    for bad in ['let r = (cat', 'let r = spawn cat &', 'cat |', 'fn f {\ncat >\n}', "let x = 'abc"]:
        inspect(prefix + bad, 2)

    invalid_lines = [invalid, 'true && echo ok &', 'false || echo ok &',
                     'await', 'cancel', 'if await {', 'if cancel {', 'if await a b {']
    for valid in ['true && echo ok', 'echo ok &', "echo '&& ok &'", 'if await job {\n}', 'if cancel job {\n}']:
        inspect(prefix + valid, 0)

    def check(fd, command, until):
        for line in invalid_lines:
            source_text = prefix + line + ('\n}' if line.endswith(' {') else '')
            reason = inspect(source_text, 2).strip().removeprefix(b'rush: ')
            assert reason.startswith('2 行目: '.encode()), reason
            os.write(fd, (prefix + line).encode())
            until(reason)
            os.write(fd, b'\x03')
            until(b'\x1b[?2004l')
            until(b'%> ')
            assert not (root/'marker').exists()
    session(home, check)
    print('PASS: --check and live diagnostic match, no creation, expansion or FIFO wait')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-parity-') as home:
        parity(home)
    with tempfile.TemporaryDirectory(prefix='rush-typed-') as home:
        typed(home)
    with tempfile.TemporaryDirectory(prefix='rush-check-') as home:
        static_check(home)
    with tempfile.TemporaryDirectory(prefix='rush-automation-') as home:
        toggle(home)
