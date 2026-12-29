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
                         'echo $r.status > status',
                         'let bad = ./fail | cat', 'cat <<< $bad.stdout > raw',
                         'cat <<< $bad.stderr > errors',
                         'printf "%s\\n" ...$bad.statuses $bad.status > codes'])
    for mode in ['script', 'editor']:
        root = Path(home)/mode
        root.mkdir()
        tool = root/'producer'
        tool.write_text("#!/bin/sh\necho once >> count\nprintf '%s\\0' \"$@\" > args\ncat input\n")
        tool.chmod(0o700)
        failure = root/'fail'
        failure.write_text(r'''#!/bin/sh
echo once >> attempts
printf 'out\000\377\n'
printf 'err\000\376\n' >&2
exit 17
''')
        failure.chmod(0o700)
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
                               ('actual', payload), ('status', b'0\n'), ('attempts', b'once\n'),
                               ('raw', b'out\0\xff\n'), ('errors', b'err\0\xfe\n'), ('codes', b'17\n0\n0\n')]:
            assert (root/name).read_bytes() == expected, (mode, name)
    print('PASS: identical script and editor pipeline, argv, JSON, bytes, status and single launch')


def redraw(fd, until, keys):
    # Inspect only the final repaint, never a stale match from before Alt-L/Tab.
    os.write(fd, (keys + '\x0c\x03').encode())
    before = until(b'\x1b[H\x1b[J')
    frame = until(b'\x1b[?2004l')
    until(b'%> ')
    assert b'PRIVATE-BODY' not in before + frame
    return frame.decode()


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

        command('alias blocked cd')
        for expr in ['true &', 'echo ok | blocked', 'echo ' + 'x ' * 95 + 'y']:
            frame = redraw(fd, until, expr + key)
            assert '%> ' + expr in frame and 'let r =' not in frame, frame
        command('alias blocked cat')
        expr = "blocked < 'in' | cat 2>&1 > later"
        frame = redraw(fd, until, expr + key)
        assert 'let r = ' + expr in frame and 'stdin=<file, stdout/stderr 各8 MiB' in frame, frame
        frame = redraw(fd, until, expr + key + key)
        assert '%> ' + expr in frame and 'stdin=' not in frame, frame
        assert not (root/'later').exists()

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
        command('alias show table')
        assert 'value' in edit('show rec\t','show records',' json')
        assert "table 'recZ" in redraw(fd, until, "table 'rec\tZ")
        command('alias table echo')
        assert 'table records jsZ' in redraw(fd, until, 'table records js\tZ')
        command('unalias table')
        command('unpin records')
        edit('table rec\tZ','table recZ')
        command('alias await echo')
        command('let job = spawn true')
        assert 'try: await job' in redraw(fd, until, 'try: await jo\t')
        assert 'for x in await joZ' in redraw(fd, until, 'for x in await jo\tZ')
        assert 'await\u3000joZ' in redraw(fd, until, 'await\u3000jo\tZ')
        edit('try: await $jo\t','try: await $job')
        edit('cancel jo\tZ','cancel joZ')
        command('let job = spawn printf PRIVATE-BODY')
        edit('let r = await jo\t','await job')
        edit('await jo\tZ','await joZ')
        assert '12' in edit('echo $r.le\t','echo $r.len()')
        assert 'PRIVATE-BODY' in edit('echo $r.tex\t','echo $r.text()')
        assert 'PRIVATE-BODY' in edit('cat <<< $r.stdo\t','cat <<< $r.stdout')
        assert 'pin-from copy r.stdout' in redraw(fd, until, 'pin-from copy r.stdo\t')
        assert '(echo $r.duration' in redraw(fd, until, 'let x = (echo $r.dur\t')
        for prefix in ["echo '$r.tex", 'echo "$r.tex', 'let x = (echo $r.tex', 'cat <<< $r.tex']:
            assert prefix + 'Z' in redraw(fd, until, prefix + '\tZ'), prefix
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

    (root/'linked').symlink_to('fifo')
    for path in ['fifo', 'linked']:
        rejected = subprocess.run([RUSH, '--check', path], cwd=root, env=dict(HOME=home, PATH='/usr/bin:/bin'),
                                  capture_output=True, timeout=3)
        assert rejected.returncode == 1, rejected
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
        # An accepted Enter line and a Ctrl+J line belong to the same block.
        # Inspect the final repaint: a partially typed return can be invalid.
        headers = ['fn f {', 'if true {', 'printf bad > marker']
        for separate in [False, True]:
            for line, code in [('return 23', 0), ('return 256', 2)]:
                reason = inspect('\n'.join([*headers, line, '}', '}']), code).strip().removeprefix(b'rush: ')
                if separate:
                    for header in headers:
                        command(header, False)
                        until(b'... ')
                frame = redraw(fd, until, line if separate else '\n'.join([*headers, line]))
                assert '先行行が未確定' in frame and '関数内専用' not in frame, frame
                if code:
                    assert reason.startswith('4 行目: '.encode()) and reason.decode() in frame, frame
                else:
                    assert '行目:' not in frame, frame
                assert not (root/'marker').exists()
            assert '関数内専用' in redraw(fd, until, 'return 23')
        print('PASS: --check and live nested return diagnostics match for Enter and Ctrl+J; no write')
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
