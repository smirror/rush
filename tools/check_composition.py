"""Compare raw data separately from the instrumented timing runs (macOS/Linux)."""
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile

from bench_composition import OLD, NEW


# Log argv and the inputs/outputs of both consumers. Pin metadata and path
# arguments are not part of the aggregate; feed wc on stdin on both versions.
PROBE = '''import sys, os, subprocess as sp
from pathlib import Path
cmd = Path(sys.argv[0]).name
args = sys.argv[1:]
if cmd == 'cat':
    with open('args', 'ab') as f:
        f.write(b''.join(os.fsencode(s)+b'\\0' for s in args))
    os.execv('/bin/cat', ['cat', *args])
paths = [a for a in args if a != '-l']
raw = Path(paths[0]).read_bytes() if paths else sys.stdin.buffer.read()
Path(cmd+'-in').write_bytes(raw)
result = sp.check_output(['/usr/bin/'+cmd]+(['-l'] if cmd == 'wc' else []), input=raw)
Path(cmd+'-out').write_bytes(result)
sys.stdout.buffer.write(result)
'''


def measure(folder, binary, source):
    folder.mkdir()
    env = dict(PATH=f'{folder}:/usr/bin:/bin', TMPDIR=str(folder), HOME=str(folder), LC_ALL='C')
    (folder/'report').write_text(source)
    names = ['a b', 'c', 'd', 'e']
    for name in names:
        (folder/name).write_bytes(b'b\na\na\n')
    for name in ['cat', 'uniq', 'wc']:
        tool = folder/name
        tool.write_text(f'#!{sys.executable}\n'+PROBE)
        tool.chmod(0o700)
    for args in [['--check', 'report'], ['report', *names]]:
        r = sp.run([binary, *args], cwd=folder, env=env, stdin=sp.DEVNULL,
                   check=True, timeout=10, capture_output=True)
    record = [(folder/f).read_bytes() for f in ['args', 'uniq-in', 'wc-in', 'uniq-out', 'wc-out']]
    data = b'a\n'*8 + b'b\n'*4
    assert record[:4] == [b'a b\0c\0d\0e\0', data, data, b'a\nb\n']
    assert record[4].strip() == b'12' and r.stdout.endswith(b''.join(record[3:]))
    print(folder.name, 'argv, 2 inputs, 2 outputs:', [len(b) for b in record], repr(record[-1]))
    return record


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-compare-') as tmp:
        root = Path(tmp)
        old = root/'old'
        old.mkdir()
        archive = sp.check_output(['git', 'archive', '79ac004', 'Cargo.toml', 'src'])
        sp.run(['tar', '-xf', '-', '-C', old], input=archive, check=True)
        shutil.copyfile('Cargo.lock', old/'Cargo.lock')
        # The current manifest also depends directly on serde. Let Cargo
        # adjust only the isolated historical copy's root dependency list.
        sp.run(['cargo', 'build', '--quiet', '--offline', '--bin', 'rush'],
               cwd=old, check=True, timeout=120)
        before = measure(root/'79ac004', old/'target/debug/rush', OLD)
        after = measure(root/'current', Path('target/debug/rush').resolve(), NEW)
        assert before == after
    assert not root.exists()
    print('PASS byte identity and fixture cleanup')
