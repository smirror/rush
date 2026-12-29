"""Run the native offline regression suite from the repository root."""
import argparse
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from check_composition import measure, OLD, NEW


def run(*cmd, timeout=300):
    print('+', *cmd, flush=True)
    sp.run(cmd, check=True, timeout=timeout)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--without-lints', action='store_true', help='minimal image lacking rustfmt/clippy')
    p.add_argument('--startup', action='store_true', help='also enforce the macOS native startup gate')
    args = p.parse_args()
    if args.startup and sys.platform != 'darwin':
        p.error('the startup gate is measured on macOS only')
    if not __debug__:
        p.error('Python assertions are required')
    flags = ['--locked', '--offline', '-j', '2']
    if not args.without_lints:
        run('cargo', 'fmt', '--all', '--', '--check')
    run('cargo', 'check', '--all-targets', *flags)
    if not args.without_lints:
        run('cargo', 'clippy', '--all-targets', *flags, '--', '-D', 'warnings')
    # Several PTY/editor unit tests exercise real 5 ms limits. Don't run
    # unrelated tests concurrently against those same wall-clock budgets.
    run('cargo', 'test', *flags, '--', '--test-threads=1')
    for profile in ('debug', 'release'):
        run('cargo', 'build', '--bins', *flags, *(['--release'] if profile == 'release' else []))
        exe = Path('target', profile, 'rush').resolve(strict=True)
        with tempfile.TemporaryDirectory(prefix='rush-aggregate-') as tmp:
            root = Path(tmp)
            assert measure(root/'old', exe, OLD) == measure(root/'new', exe, NEW)
        assert not root.exists()
    suites = sorted(Path('tests').glob('*_pty.py'))
    assert suites
    for suite in suites:
        run(sys.executable, '-B', str(suite), timeout=180)
    print('PASS native scripts (debug and release), PTYs (debug):', len(suites), flush=True)
    if args.startup:
        run(sys.executable, '-B', 'tools/bench_gate.py')


if __name__ == '__main__':
    main()
