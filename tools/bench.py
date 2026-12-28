"""Measure interactive rush and macOS Bash on fresh controlling PTYs."""

import argparse
import errno
import fcntl
import os
from pathlib import Path
import signal
import statistics
import struct
import tempfile
import termios
from time import perf_counter_ns


PROMPT = "rush 🙂 %> "
BASH = ["/bin/bash", "--noprofile", "--norc", "-i"]


def timeout(signum, frame):
    raise TimeoutError("shell did not finish the PTY trial within 5 seconds")


def trial(argv, no_preview):
    with tempfile.TemporaryDirectory(prefix="rush-bench-") as home:
        env = dict(
            HOME=home, TMPDIR=home, PATH="/usr/bin:/bin", LANG="en_US.UTF-8",
            TERM="xterm-256color", PS1=PROMPT, BASH_SILENCE_DEPRECATION_WARNING="1",
        )
        if no_preview:
            env["RUSH_NO_PREVIEW"] = "1"

        start = perf_counter_ns()
        pid, fd = os.forkpty()
        if not pid:
            try:
                os.chdir(home)
                fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
                signal.signal(signal.SIGPIPE, signal.SIG_DFL)
                os.execve(argv[0], argv, env)
            finally:
                os._exit(127)

        pending = b""

        def expect(token):
            nonlocal pending
            while token not in pending:
                chunk = os.read(fd, 4096)
                if not chunk:
                    raise RuntimeError(f"EOF waiting for {token!r}: {pending!r}")
                pending += chunk
                # Answer a cursor position query instead of timing its fallback timeout.
                if b"\x1b[6n" in pending:
                    os.write(fd, b"\x1b[1;1R")
                    pending = pending.replace(b"\x1b[6n", b"")
            pending = pending.partition(token)[2]
            return perf_counter_ns()

        try:
            signal.alarm(5)
            startup = expect(PROMPT.encode()) - start
            if termios.tcgetattr(fd)[3] & termios.ECHO:
                raise RuntimeError("kernel echo is enabled; cannot measure editor response")
            start = perf_counter_ns()
            os.write(fd, b"/")
            response = expect(b"/") - start

            # Quoting keeps the output marker out of the editor's echoed input.
            os.write(fd, b"bin/echo 'RUSH_'OKZ")
            expect(b"Z")
            start = perf_counter_ns()
            os.write(fd, b"\r")
            launch = expect(b"RUSH_OKZ\r\n") - start
            expect(PROMPT.encode())

            # Measure editing a wrapped line, not the time to type its prefix.
            # End with a distinct marker so earlier partial repaints cannot win.
            os.write(fd, b"echo " + b"a" * 506 + b"Q")
            expect(b"Q")
            start = perf_counter_ns()
            os.write(fd, b"\x01b\x05~")  # Home, insert, End, append
            redraw = expect(b"~") - start
            os.write(fd, b"\x15exit\r")
            # macOS can delay exit until the master drains the last output.
            try:
                while os.read(fd, 4096):
                    pass
            except OSError as error:
                if error.errno != errno.EIO:  # Linux PTY EOF
                    raise
            _, status = os.waitpid(pid, 0)
            pid = None
            if status != 0:
                raise RuntimeError(f"{argv[0]} failed: wait status {status}")
            return startup, response, launch, redraw
        finally:
            signal.alarm(0)
            os.close(fd)
            if pid is not None:
                try:
                    os.kill(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                os.waitpid(pid, 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rush", nargs="?", type=Path, default=Path("target/release/rush"))
    parser.add_argument("-n", type=int, default=15, help="trials per shell (default: 15)")
    args = parser.parse_args()
    if args.n < 1 or not os.access(args.rush, os.X_OK) or not args.rush.is_file():
        parser.error("provide an executable rush binary and a positive trial count")

    signal.signal(signal.SIGALRM, timeout)
    no_preview = os.getenv("RUSH_NO_PREVIEW") == "1"
    shells = {"rush": [str(args.rush.resolve())], "bash": BASH}
    results = {name: [] for name in shells}
    for i in range(args.n + 1):
        for name in (reversed(shells) if i % 2 else shells):
            sample = trial(shells[name], name == "rush" and no_preview)
            if i:  # Discard one warm-up per shell.
                results[name].append(sample)

    print(f"n={args.n}, RUSH_NO_PREVIEW={'1' if no_preview else 'unset'}, median (ms)")
    print("shell     prompt      input     launch   edit512")
    for name, samples in results.items():
        values = [statistics.median(col) / 1e6 for col in zip(*samples)]
        print(f"{name:5}", *(f"{value:10.4f}" for value in values))
        if args.n > 1:
            quartiles = [statistics.quantiles(col, method='inclusive') for col in zip(*samples)]
            print('  IQR', *(f'{(q[2] - q[0]) / 1e6:10.4f}' for q in quartiles))


if __name__ == "__main__":
    main()
