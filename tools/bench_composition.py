"""Time the first aggregate, not pin's metadata. Fresh cwd per sample."""
from pathlib import Path
import os, select, statistics, subprocess, sys, tempfile, time

OLD = '''fn gather files {
    for file in files {
        cat $file >> spool
    }
}
gather argv
pin rows sort < spool
uniq @file:rows
wc -l @file:rows
'''
NEW = '''fn gather files {
    cat ...$files | sort
}
let r = gather argv
uniq <<< $r.stdout
wc -l <<< $r.stdout
'''


def sample(source):
    with tempfile.TemporaryDirectory(prefix='rush-compose-') as tmp:
        p = Path(tmp)
        (p/'demo.rush').write_text(source)
        names = ['a b', 'c', 'd', 'e']
        for name in names:
            (p/name).write_bytes(b'b\na\na\n')
        for name in ['cat', 'sort', 'uniq', 'wc']:
            tool = p/name
            tool.write_text(f'''#!/bin/sh
printf '%s\\n' {name} >> launches
if [ "{name}" = uniq ] || [ "{name}" = wc ]; then
    for path do
        if [ -f "$path" ]; then
            printf '%s\\n' "$path" >> paths
            exec < "$path"
            set --
        fi
    done
fi
exec /usr/bin/{name} {"-l" if name == 'wc' else '"$@"'}
'''.replace('/usr/bin/cat ', '/bin/cat '))
            tool.chmod(0o700)
        env = dict(HOME=tmp, TMPDIR=tmp, PATH=tmp+':/usr/bin:/bin', LC_ALL='C')
        start = time.monotonic_ns()
        with subprocess.Popen([Path('target/release/rush').resolve(), 'demo.rush', *names], cwd=p,
                              env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, bufsize=0) as proc:
            try:
                def line():
                    assert select.select([proc.stdout], [], [], 5)[0]
                    return proc.stdout.readline()
                row = line()
                if row.startswith(b'[pin '):
                    row = line()
                elapsed = (time.monotonic_ns()-start)/1e6
                assert row == b'a\n' and line() == b'b\n' and line().strip() == b'12'
                assert proc.wait(timeout=5) == 0
            finally:
                if proc.poll() is None:
                    proc.kill()
        runs = (p/'launches').read_text().splitlines()
        paths = set((p/'paths').read_text().splitlines()) if (p/'paths').exists() else set()
        assert all(not Path(name).exists() for name in paths)
        files = len(paths) + int((p/'spool').exists())
    assert not p.exists()
    return elapsed, len(runs), files


if __name__ == '__main__':
    source = {'before': OLD, 'after': NEW}[sys.argv[1]]
    times, runs, files = zip(*(sample(source) for _ in range(15)))
    a, m, b = statistics.quantiles(times, method='inclusive')
    print(f'n=15 first ms={m:.4f} IQR={b-a:.4f} launches={set(runs)} data files={set(files)}')
