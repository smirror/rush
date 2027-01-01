"""Function stage semantics: same typed atoms, independent scope, real pipes."""
import os
import subprocess
from pathlib import Path
import tempfile
import time
from composition_pty import run, tool
from jobs_pty import session


def capture(root):
    tool(root, 'emit', r'''printf '%s\000\377' "$1"
printf 'err:%s\000' "$1" >&2''')
    tool(root, 'render', 'touch external')
    definition = """alias printit emit
let label = 'outer'
fn render arg {
    let label = 'inner'
    printit $arg
    if label == 'inner' {
        return 37
    }
    touch wrong
}
fn nested arg {
    render arg
}
"""
    arg = "'a b | $label & *'"
    direct = run(root, definition + 'nested ' + arg)
    assert direct.returncode == 37 and direct.stdout == b'a b | $label & *\0\xff', direct
    assert direct.stderr == b'err:a b | $label & *\0', direct
    for call in ['let r = nested ', 'let j = spawn nested ']:
        code = definition + call + arg + '\n'
        if 'spawn' in call:
            code += 'let r = await j\n'
        result = run(root, code + 'cat <<< $r.stdout\ncat <<< $r.stderr\nprintf "%s:%s" $r.status $label')
        assert result.returncode == 0 and result.stderr == b'', result
        assert result.stdout == direct.stdout + direct.stderr + b'37:outer', result
    r = run(root, "fn fail {\ntry: false\ntouch wrong\n}\nlet r = fail\ncat <<< $r.stderr\nprintf %s $r.status")
    assert r.returncode == 0 and b'try:' in r.stdout and r.stdout.endswith(b'1'), r
    r = run(root, "fn one {\nfor x in stream lines yes {\nreturn 31\n}\ntouch wrong\n}\nlet r = one\necho $r.status")
    assert r.stdout == b'31\n', r
    assert not (root/'external').exists() and not (root/'wrong').exists()
    print('PASS direct/capture/spawn: alias, typed atoms, binary stdout/stderr, nested return, try and stream')


def short_circuit(root):
    tool(root, 'choose', 'touch wrong')
    tool(root, 'emit', '''printf '%s' "$1"; printf diag >&2; exit "$2"''')
    for body, output, status in [
        ('false || printf ok', b'ok', 0),
        ('true && emit $arg 0', b'a && b | c', 0),
        ('false && touch wrong', b'', 1),
        ('true || touch wrong', b'', 0),
        ('false | true && emit $arg 23', b'a && b | c', 23),
        ('true | false || emit $arg 31 && touch wrong', b'a && b | c', 31),
    ]:
        err = b'diag' if 'emit' in body else b''
        definition = 'fn choose arg {\n' + body + '\n}\nfn wrap arg {\nchoose arg\n}\n'
        for name in ['choose', 'wrap']:
            call = name + " 'a && b | c'"
            direct = run(root, definition + call)
            assert (direct.stdout, direct.stderr, direct.returncode) == (output, err, status), (body, direct)
            for expr in ['let r = '+call, 'let j = spawn '+call+'\nlet r = await j']:
                result = run(root, definition+expr+'\ncat <<< $r.stdout\ncat <<< $r.stderr\nprintf :%s $r.status')
                assert result.returncode == 0 and result.stderr == b'', (body, result)
                assert result.stdout == output+err+b':'+str(status).encode(), (body, result)
            stream = run(root, definition+'for x in stream lines '+call+' {\nprintf %s $x\n}')
            assert (stream.stdout, stream.returncode) == (output, status), (body, stream)
            assert stream.stderr.startswith(err) and (b'stream:' in stream.stderr) == bool(status), (body, stream)
            assert not (root/'wrong').exists(), body
    print('PASS 6 short-circuit bodies x direct/nested x run/capture/spawn/stream: argv, bytes, status, no fallback')


def quoted_atoms(root):
    from composition_pty import RUSH
    tool(root, 'show', 'touch fallback')
    tool(root, 'emit', r'''printf '%s:' "$#"; printf '<%s>' "$@"''')
    definition = 'fn show x {\nemit $x\nreturn 0\n}\n'

    def check_file():
        return subprocess.run([RUSH, '--check', 'test.rush'], cwd=root, env=dict(HOME=str(root), PATH='.:/usr/bin:/bin'),
                              stdin=subprocess.DEVNULL, capture_output=True, timeout=5)

    for quote, value in [('"', 'end\\'), ("'", 'end\\'), ('"', 'a) | && > $x * 終\\'),
                         ('"', 'two\\\\'), ('"', ''), ("'", '" and ) \\')]:
        call = 'show ' + quote + value + quote
        expected = b'1:<' + value.encode() + b'>'
        for expr in [call, 'let r = '+call+'\ncat <<< $r.stdout',
                     'let j = spawn '+call+'\nlet r = await j\ncat <<< $r.stdout',
                     'for x in stream chunks '+call+' {\ncat <<< $x\n}',
                     call+' | cat', 'true | '+call+' | cat', 'true | '+call,
                     'let v = (true | '+call+' | cat).text()\nprintf %s $v',
                     'let v = ('+call.replace('show ', 'show 2>&1 ', 1)+').text()\nprintf %s $v']:
            r = run(root, definition + expr)
            assert (r.stdout, r.stderr, r.returncode) == (expected, b'', 0), (expr, r)
            checked = check_file()
            assert checked.returncode == 0, (expr, checked.stderr)

    for expr in ['show "end\\"', 'show "end\\" | cat']:
        r = run(root, 'fn wrap {\n' + expr + '\n}\n' + definition + 'wrap')
        assert (r.stdout, r.stderr, r.returncode) == (b'1:<end\\>', b'', 0), (expr, r)
        checked = check_file()
        assert checked.returncode == 0, (expr, checked.stderr)
        (root/'test.rush').write_text(expr + '\n' + definition)
        checked = check_file()
        assert checked.returncode != 0, (expr, checked)

    for suffix in ['>', '<']:
        call = 'show > out\\' + suffix + r''' "end\"'''
        for expr in [call, 'let r = ('+call+').text()']:
            r = run(root, definition + expr)
            assert (r.returncode, r.stderr, r.stdout) == (0, b'', b''), (expr, r)
            dest = root/('out'+suffix)
            assert dest.read_bytes() == b'1:<end\\>', expr
            dest.unlink()
            checked = check_file()
            assert checked.returncode == 0, (expr, checked.stderr)

    multi = definition + 'fn pair left right {\nemit $left $right\nreturn 0\n}\n'
    pair = r'''pair "first \" "second\"'''
    for expr in [pair, 'let r = '+pair+'\ncat <<< $r.stdout', 'true | '+pair+'|cat']:
        r = run(root, multi + expr)
        assert (r.stdout, r.stderr, r.returncode) == (b'2:<first \\><second\\>', b'', 0), (expr, r)
    # The same sequence is not a closed string for an external command or path.
    for expr in ['emit "end\\"', 'unknown "end\\"', 'show "ok" > "end\\"',
                 'true | show "bad', 'show "bad | touch wrong']:
        r = run(root, definition + expr)
        assert r.returncode != 0 and r.stdout == b'', (expr, r)
    r = run(root, definition + r'''emit "end\"ok" | cat''')
    assert (r.stdout, r.returncode) == (b'1:<end"ok>', 0), r
    assert not (root/'fallback').exists() and not (root/'wrong').exists()

    def check(fd, command, until):
        command(definition.rstrip())
        for expr in ['show "end\\" | cat', 'let r = (show "end\\")', 'let r = (show 2>&1 "end\\")']:
            os.write(fd, b'\x1b[200~'+expr.encode()+b'\x1b[201~')
            until('[未実行] '.encode())
            text = until(b'\x1b[').decode()
            assert '関数 "show"' in text and '閉じ' not in text, (expr, text)
            os.write(fd, b'\x03')
            until(b'\x1b[?2004l')
            until(b'%> ')
    session(str(root), check)
    print('PASS 6 quoted atoms x 9 modes: exact argv/output, --check, PTY, 2>&1, shell escapes and malformed inputs')


def resolved_spread(root):
    tool(root, 'record', r'''echo called >> calls; printf '%s\0' "$@"''')
    tool(root, 'pin', 'touch fallback')
    values = ['two words', '', 'a\nb', '*', '@bad', '>', '...$argv']
    source = """alias pin record
let label = (printf 'a > b\\n').text()
let option = ++ '--name=' $label
"""
    for call, args in [
        ('pin ...$argv', values),
        ('pin $option ...$argv', ['--name=a > b\n', *values]),
        (r"""pin '...$argv' "...$argv" \...$argv""", ['...$argv'] * 3),
    ]:
        expected = b''.join(arg.encode() + b'\0' for arg in args)
        for expr in ['try: '+call, 'let r = '+call+'\ncat <<< $r.stdout']:
            r = run(root, source + expr, values)
            assert (r.returncode, r.stdout, r.stderr) == (0, expected, b''), (expr, r)
            assert (root/'calls').read_bytes() == b'called\n'
            (root/'calls').unlink()
    definition = source + 'fn pin items {\nrecord local ...$items\nreturn 37\n}\n'
    for expr in ['try: pin argv\ntouch continued', 'let r = pin argv\ncat <<< $r.stdout\nexit $r.status']:
        r = run(root, definition + expr, values)
        assert r.returncode == 37 and r.stdout == b'local\0' + b''.join(v.encode()+b'\0' for v in values), r
        assert (root/'calls').read_bytes() == b'called\n' and not (root/'continued').exists()
        (root/'calls').unlink()
    for call in ['pin ...$argv', 'alias p pin\np ...$argv', 'alias p pin key\np ...$argv']:
        r = run(root, call+'\ntouch continued', ['record'])
        assert r.returncode == 2 and not (root/'continued').exists(), (call, r)
    assert not (root/'calls').exists() and not (root/'fallback').exists()
    print('PASS resolved pin vs alias: literal and expanded argv, concat, try, capture, no list-selected command')


def stages(root):
    source = """fn generate arg {
    printf %s $arg
    return 23
}
fn filter {
    tr a-z A-Z
    return 24
}
fn end {
    cat
    return 25
}
let x = 'a b | c'
let r = generate x | filter | end
cat <<< $r.stdout
for code in r.statuses {
    printf ':%s' $code
}
printf ':%s' $r.status
"""
    r = run(root, source)
    assert r.stdout == b'A B | C:23:24:25:25' and r.stderr == b'', r
    data = bytes(range(256)) * 8193
    (root/'bytes').write_bytes(data)
    passthrough = 'fn pass {\ncat\nreturn\n}\n'
    for line in ('pass < bytes | cat', 'cat bytes | pass | cat', 'cat bytes | pass',
                 'let r = cat bytes\npass <<< $r.stdout | pass',
                 'pass < bytes > out\ncat out'):
        r = run(root, passthrough + line)
        assert r.stdout == data and not r.stderr and not r.returncode, (line, len(r.stdout), r.stderr[:250])
    r = run(root, 'fn produce {\nyes\n}\nproduce | head -n 1')
    assert not r.returncode and r.stdout == b'y\n', r
    r = run(root, "fn output {\nprintf 'ok\\n'\nreturn 4\n}\noutput | cat && printf next\nfalse && output | touch wrong")
    assert r.stdout == b'ok\nnext' and r.returncode == 1 and not (root/'wrong').exists(), r
    r = run(root, "fn change {\ncd /\npwd\n}\nchange | cat\npwd")
    assert r.stdout.splitlines() == [b'/', os.fsencode(root.resolve())], r
    print('PASS first/middle/last stages, statuses, 2 MiB+ binary, backpressure, short circuit, scope and early reader exit')


def interactive(root):
    tool(root, 'hold', 'trap "" INT; echo $$ > alive; exec sleep 12')
    (root/'.rushrc').write_text('path prepend .\n')
    def check(fd, command, until):
        command('fn readfn {\nhead -n 1\nreturn\n}')
        command('readfn | tr a-z A-Z', False)
        os.write(fd, b'foreground\n')
        until(b'FOREGROUND\r\n')
        until(b'%> ')
        command('fn waitfn {\ntrue\nhold\n}')
        command('fn nested {\nfor x in stream lines hold {\ntrue\n}\n}')
        command('fn nestedbody {\nfor x in stream lines echo x {\nhold\n}\n}')
        command('fn nestedjob {\nlet j = spawn hold\nlet r = await j\n}')
        for invocation in ['printf x | waitfn', 'let r = waitfn', 'let r = printf x | waitfn | cat', 'let j = spawn waitfn',
                           'let j = spawn nested', 'let r = nestedbody', 'let j = spawn nestedjob']:
            marker = root/'alive'
            if marker.exists():
                marker.unlink()
            command(invocation, 'spawn' in invocation)
            deadline = time.monotonic() + 4
            while not marker.exists() or not marker.stat().st_size:
                assert time.monotonic() < deadline, invocation
                time.sleep(.01)
            pid = int(marker.read_text())
            os.kill(pid, 0)
            if 'spawn' in invocation:
                command('let result = cancel j')
                assert '137' in command('echo $result.status')
            else:
                os.write(fd, b'\x03')
                until(b'%> ')
            assert 'recovered' in command('echo recovered')
            while True:
                try:
                    os.kill(pid, 0)
                except ProcessLookupError:
                    break
                assert time.monotonic() < deadline, (invocation, pid)
                time.sleep(.01)
    session(str(root), check)
    print('PASS Ctrl+C/cancel: function stages including nested stream producer/body/spawn, child gone, REPL restored')


def resume_redirect(root):
    def check(fd, command, until):
        command("fn stopfn {\nsh -c 'printf ready >&2; sleep 0.5'\ntry: false\n}")
        for number, resume in [(1, 'fg 1 || touch wrong'), (2, 'try: fg 2')]:
            command('stopfn > out', False)
            until(b'ready')
            os.write(fd, b'\x1a')
            until(b'%> ')
            assert f'[{number}] Stopped' in command('jobs')
            output = command(resume)
            assert output.count('try: 終了コード 1') == 1, output
            assert not (root/'wrong').exists(), output
            assert 'stopfn' not in command('jobs')
    session(str(root), check)
    print('PASS resumed redirected function still reports inner failure once')


def pin_collision(root):
    (root/'.rushrc').write_text('path prepend .\n')
    dest = root/'out'
    dest.write_bytes(b'untouched')
    for name in ['printf', 'pin', 'cat', 'p']:
        tool(root, name, 'touch launched')

    def check(fd, command, until):
        def hint(line):
            os.write(fd, b'\x1b[200~'+line.encode()+b'\x1b[201~')
            until('[未実行] '.encode())
            text = until(b'\x1b[').decode()
            unchanged()
            return text

        def unchanged():
            assert dest.read_bytes() == b'untouched'
            assert not (root/'launched').exists() and not (root/'invoked').exists()

        command('alias p pin')
        command('alias fixed pin result printf')
        for line in ['p result printf ok > out', 'fixed ok > out']:
            assert '結果を固定' in hint(line)
            os.write(fd, b'\x03')
            until(b'\x1b[?2004l')
            until(b'%> ')
        command('fn pin {\ntouch invoked\n}')
        command('alias late pin')
        for line in ['p result printf ok > out', 'fixed ok > out', 'late result printf ok > out',
                     'p result printf ok | cat > out', 'cat > out | p result printf ok',
                     'let r = p result printf ok > out']:
            text = hint(line)
            assert '関数・実行不可' in text and '結果を固定' not in text and '上書き' not in text, (line, text)
            assert 'この位置で関数' in command(''), line
            unchanged()
        assert '関数 "pin"' in hint('pin')
        command('')
        assert (root/'invoked').exists() and not (root/'launched').exists()

    session(str(root), check)
    print('PASS pin aliases before/after function collision, downstream and capture refusal, no write/launch')


def preview(root):
    (root/'existing').write_bytes(b'original')
    (root/'data').write_bytes(b'iii\n')
    (root/'.rushrc').write_text('path prepend .\n')
    tool(root, 'cat', 'touch external; exec /bin/cat "$@"')
    def check(fd, command, until):
        command('fn f {\nprintf done\n}')
        command('alias fixed pin p cat')
        command('alias substitute sed')
        def show(line, expected, excluded=''):
            os.write(fd, b'\x1b[200~'+line.encode()+b'\x1b[201~')
            until('[未実行] '.encode())
            text = until(b'\x1b[').decode()
            assert expected in text and (not excluded or excluded not in text), (line, text)
            assert (root/'data').read_bytes() == b'iii\n' and not (root/'external').exists()
            return text
        def discard():
            os.write(fd, b'\x03')
            until(b'\x1b[?2004l')
            until(b'%> ')
        text = show('f > existing', '[警告: 上書き]')
        assert '> "existing"（上書き）' in text and '関数 "f"' in text
        assert (root/'existing').read_bytes() == b'original'
        command('')
        assert (root/'existing').read_bytes() == b'done'
        show('f >> existing', '追記', '警告: 上書き')
        assert (root/'existing').read_bytes() == b'done'
        command('')
        assert (root/'existing').read_bytes() == b'donedone'
        for line in ['pin p cat | f', 'fixed | cat | f', 'pin p cat | f > existing']:
            show(line, '全段が外部コマンドの場合のみ・実行不可', '結果を固定')
            assert '全段が外部コマンド' in command('')
            assert not (root/'external').exists() and (root/'existing').read_bytes() == b'donedone'
        show('pin p cat && f', '関数 "f"', '実行不可')
        discard()
        for line in ["sed -e's/i/x/' data", "substitute -e 's/i/x/' data"]:
            show(line, '式は未評価', '直接編集')
            assert 'xii' in command('') and (root/'data').read_bytes() == b'iii\n'
        for line, expected, excluded in [
            ('sed -i s/a/b/ data', '警告: 直接編集', ''),
            ('sed -neiscript data', '式は未評価', '直接編集'),
            ('sed -f -i data', '式は未評価', '直接編集'),
            ('sed --file=inside data', '式は未評価', '直接編集'),
            ('sed -xi data', '作用・出力型は不明', '直接編集'),
            ('sed --unknown -i data > existing', '警告: 上書き', '直接編集'),
            ('chmod -XR 777 data', '作用・出力型は不明', '再帰権限変更'),
            ('rm -Xrecursive data', '確認動作は不明', '再帰削除'),
            ('find . -name -delete', '検索・オプション', '警告: 検索結果を削除'),
            ('find . -delete --unknown', '位置と意味を確認', '警告: 検索結果を削除'),
            ('find . -delete --help', '位置と意味を確認', '警告: 検索結果を削除'),
        ]:
            show(line, expected, excluded)
            discard()
        assert (root/'existing').read_bytes() == b'donedone'
    session(str(root), check)
    print('PASS inactive vs executed redirects, pin whole-pipeline rejection, sed option operands and unknown risks')


if __name__ == '__main__':
    for case in (capture, short_circuit, quoted_atoms, resolved_spread, stages, interactive, resume_redirect, pin_collision, preview):
        with tempfile.TemporaryDirectory(prefix='rush-functions-') as home:
            case(Path(home))
        assert not Path(home).exists()
