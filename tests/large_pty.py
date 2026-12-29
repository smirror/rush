"""An explicit byte stream can be consumed twice without a whole-output capture."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile
import time
from composition_pty import run, tool
from jobs_pty import RUSH, session


def compare(root):
    # The producer withholds all but the first block until the interpreter
    # has actually used the first item. A collect-then-iterate implementation
    # would fail even if it removed the ordinary 8 MiB capture limit.
    tool(root, 'send', '''echo start >> launches
printf 'ready\\377\\000'
n=0
while [ ! -s transformed ]; do
    n=$((n+1)); [ "$n" -lt 100 ] || exit 42
    sleep .02
done
exec cat data''')
    block = bytes(range(256))*256
    with (root/'data').open('wb') as data:
        for _ in range(9*16):
            data.write(block)
        data.write(b'end')
    script = root/'large.rush'
    script.write_text('''for chunk in stream chunks ./send {
    try: cat <<< $chunk >> original
    try: tr a-z A-Z <<< $chunk >> transformed
}
''')
    env = dict(HOME=str(root), PATH='/usr/bin:/bin', TMPDIR=str(root), LC_ALL='C')
    start = time.monotonic()
    with subprocess.Popen([RUSH,script], cwd=root, env=env, stdin=subprocess.DEVNULL) as p:
        while not (root/'transformed').exists() or not (root/'transformed').stat().st_size:
            if p.poll() is not None or time.monotonic()-start > 5:
                p.kill()
                raise AssertionError('no first output')
            time.sleep(.002)
        first = time.monotonic()-start
        try:
            assert p.wait(timeout=90) == 0
        except subprocess.TimeoutExpired:
            p.kill()
            raise
    assert (root/'launches').read_bytes() == b'start\n'
    expected = b'ready\xff\0' + (root/'data').read_bytes()
    assert (root/'original').read_bytes() == expected
    assert (root/'transformed').read_bytes() == expected.upper()
    print(f'PASS 1 launch, {len(expected)} bytes x2, exact original and ASCII uppercase; first observed {first*1000:.1f} ms')

    # wait4 just the interpreter. Do not include the observer or its expected
    # output buffer in the memory comparison. Use fresh child processes.
    script.write_text('for chunk in stream chunks cat data {\nlet copy = $chunk\n}\n')
    peaks = []
    for mib in (1, 32):
        with (root/'data').open('wb') as data:
            for _ in range(mib * 16):
                data.write(block)
        p = subprocess.Popen([RUSH,script], cwd=root, env=env, stdin=subprocess.DEVNULL)
        _, status, usage = os.wait4(p.pid, 0)
        p.returncode = os.waitstatus_to_exitcode(status)
        assert p.returncode == 0
        peaks.append(round(usage.ru_maxrss/(1024 if sys.platform == 'darwin' else 1)))
    print('interpreter peak KiB at 1/32 MiB:', peaks)
    assert peaks[1] - peaks[0] < 8192
    assert set(p.name for p in root.iterdir()) == {'send','data','large.rush','launches','original','transformed'}


def cancellation(root):
    tool(root, 'fail', 'printf partial; exit 28')
    r = run(root, 'for chunk in stream chunks ./fail {\ncat <<< $chunk\n}\ntouch wrong')
    assert r.stdout == b'partial' and r.returncode == 28 and not (root/'wrong').exists(), r
    tool(root, 'block', 'trap "" INT; echo $$ > pid; printf "\\377"; exec sleep 12')
    def check(fd, command, until):
        command('for block in stream chunks ./block {\ncat <<< $block > seen\n}', False)
        start = time.monotonic()
        while not (root/'seen').exists() or not (root/'seen').stat().st_size:
            assert time.monotonic()-start < 4
            time.sleep(.01)
        pid = int((root/'pid').read_text())
        assert (root/'seen').read_bytes() == b'\xff'
        os.kill(pid, 0)
        os.write(fd, b'\x03')
        until(b'%> ')
        assert 'recovered' in command('echo recovered')
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            pass
        else:
            raise AssertionError('producer not reaped')
    session(str(root), check)
    print('PASS failed producer and Ctrl+C after first block, no surviving producer')


if __name__ == '__main__':
    for case in (compare, cancellation):
        with tempfile.TemporaryDirectory(prefix='rush-large-') as home:
            case(Path(home))
        assert not Path(home).exists()
