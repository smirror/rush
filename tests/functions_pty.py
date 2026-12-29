"""Function stage semantics: same typed atoms, independent scope, real pipes."""
import os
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


if __name__ == '__main__':
    for case in (capture, stages, interactive):
        with tempfile.TemporaryDirectory(prefix='rush-functions-') as home:
            case(Path(home))
        assert not Path(home).exists()
