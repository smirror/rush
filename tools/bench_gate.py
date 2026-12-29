"""Aggregate three independent default bench.py runs without changing its PTY trial."""
import argparse
import os
from pathlib import Path
import signal
import statistics
import tempfile

from bench import BASH, timeout, trial
from bench_completion import measure


def report(label, samples):
    row = []
    for col in zip(*samples):
        q1, med, q3 = statistics.quantiles(col, method='inclusive')
        p95 = statistics.quantiles(col, n=20, method='inclusive')[18]
        row.append('/'.join(f'{v/1e6:.6f}' for v in (med, q3-q1, p95)))
    print(label, *row, flush=True)
    return statistics.median(x[0] for x in samples) <= 4_000_000


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--baseline', action='store_true', help='report without requiring 4 ms')
    parser.add_argument('--raw', type=Path, help='create a new TSV of all timings in ns')
    args = parser.parse_args()
    if 'RUSH_NO_PREVIEW' in os.environ:
        parser.error('unset RUSH_NO_PREVIEW')
    signal.signal(signal.SIGALRM, timeout)
    exe = Path('target/release/rush').resolve(strict=True)
    shells = {'rush': [str(exe)], 'bash': BASH}
    total = {name: [] for name in shells}
    passes = []
    print('set/shell prompt input launch edit512 (median/IQR/p95 ms)')
    for group in range(1, 4):
        batch = {name: [] for name in shells}
        for i in range(62):
            for name in (reversed(shells) if i % 2 else shells):
                values = trial(shells[name], False)
                if i:
                    batch[name].append(values)
        for name in shells:
            total[name].extend(batch[name])
            passed = report(f'{group}/{name}', batch[name])
            if name == 'rush':
                passes.append(passed)
    for name in shells:
        passed = report(f'183/{name}', total[name])
        if name == 'rush':
            passes.append(passed)
    if args.raw:
        with args.raw.open('x') as out:
            print('shell\tset\ti\tprompt\tinput\tlaunch\tedit512', file=out)
            for name, samples in total.items():
                for i, row in enumerate(samples):
                    print(name, i//61+1, i%61+1, *row, sep='\t', file=out)
    with tempfile.TemporaryDirectory(prefix='rush-tab-') as directory:
        measure(Path(directory))
    assert not Path(directory).exists()
    print('4ms:', 'PASS' if all(passes) else 'FAIL', passes)
    return int(not all(passes) and not args.baseline)


if __name__ == '__main__':
    raise SystemExit(main())
