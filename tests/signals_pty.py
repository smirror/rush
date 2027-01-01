"""Run after cargo build. Signals around capture pipes, wait and terminal changes."""
import fcntl
import os
from pathlib import Path
import re
import resource
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time

if sys.flags.optimize:
    sys.exit('signals_pty.py: run without -O; its safety checks must stay enabled')

HERE = str(Path(__file__).resolve().parent)
sys.dont_write_bytecode = True  # Keep the helper import from writing into tests/.
sys.path.insert(0, HERE)
import quit_guard


RUSH = Path('target/debug/rush').resolve()
PYTHON = f"'{sys.executable}'"

# Write to each held stream; record accepted byte counts and whether it is a pipe.
PARTIAL = '''import os, signal, stat, sys, time

def partial(mode):
    written = []
    for fd, name in ((1, 'stdout'), (2, 'stderr')):
        if mode in (name, 'both'):
            count = os.write(fd, f'partial-{name}'.encode())
            written.append(f'{name}={count}:{stat.S_ISFIFO(os.fstat(fd).st_mode)}')
    with open('partial', 'w') as f:
        f.write(' '.join(written))

'''

# The direct child forks a grandchild that keeps the selected capture pipes.
HOLDER = PARTIAL + '''mode, timing = sys.argv[1:]
signal.alarm(20)
signal.signal(signal.SIGINT, signal.SIG_DFL)
with open('direct', 'w') as f:
    f.write(str(os.getpid()))
if timing == 'late':
    os.write(1, b'early-')
if os.fork() == 0:
    signal.alarm(20)
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    null = os.open(os.devnull, os.O_WRONLY)
    if mode == 'stdout':
        os.dup2(null, 2)
    if mode == 'stderr':
        os.dup2(null, 1)
    if timing != 'late':
        partial(mode)
    with open('holder.tmp', 'w') as f:
        f.write(str(os.getpid()))
    os.rename('holder.tmp', 'holder')
    if timing == 'late':
        time.sleep(0.3)
        if mode != 'stderr':
            os.write(1, b'late-out')
        if mode != 'stdout':
            os.write(2, b'late-err')
    else:
        time.sleep(20)
    os._exit(0)
if timing == 'alive':
    time.sleep(20)
os._exit(0)
'''

SLEEPER = f'''import os, signal, sys, time
signal.alarm(20)
release, report = sys.argv[1:]
if sys.platform == 'darwin':
    sys.dont_write_bytecode = True
    sys.path.insert(0, {HERE!r})
    import quit_guard
    # In a guarded run, prove this process inherited the live recipient.
    if quit_guard.arm():
        open(report + '.armed', 'w').close()
with open(report + '.group', 'w') as f:
    f.write(str(os.getpgrp()))
with open(report + '.tmp', 'w') as f:
    f.write(str(int(signal.getsignal(signal.SIGQUIT))))
os.rename(report + '.tmp', report)
# Exit once released, or once the temporary home is removed.
while os.path.exists('sleeper.py') and not os.path.exists(release):
    time.sleep(0.01)
'''

PROBE = '''import signal, sys
with open(sys.argv[1], 'w') as f:
    f.write(str(int(signal.getsignal(signal.SIGTTOU))))
'''

TTY = '''import errno, os, signal, sys, termios
signal.alarm(20)
fd = os.open('/dev/tty', os.O_RDWR)
settings = termios.tcgetattr(fd)
while True:
    try:
        termios.tcsetattr(fd, termios.TCSANOW, settings)
        break
    except termios.error as error:
        # macOS interrupts the call when a stopped job is resumed.
        if error.args[0] != errno.EINTR:
            raise
assert os.tcgetpgrp(fd) == os.getpgrp()
open(sys.argv[1], 'w').close()
'''

WORKER = '''import os, signal, time
signal.alarm(20)
continued = []
signal.signal(signal.SIGCONT, lambda *_: continued.append(1))
tty = os.open('/dev/tty', os.O_RDWR)
open('ready', 'w').close()
# Await hands over the terminal; allow any accompanying SIGCONT to arrive.
while os.tcgetpgrp(tty) != os.getpgrp():
    time.sleep(0.01)
time.sleep(0.2)
with open('continued', 'w') as f:
    f.write(str(len(continued)))
'''


# One stage stops while the other stays blocked on the pipe.
WRITER = '''import os, signal, sys, termios, time
signal.alarm(20)
fd = os.open('/dev/tty', os.O_RDWR)
settings = termios.tcgetattr(fd)
while not os.path.exists('reader.pid'):
    time.sleep(0.01)
with open('writer.tmp', 'w') as f:
    f.write(str(os.getpid()))
os.rename('writer.tmp', 'writer.pid')
if sys.argv[1] == 'tty':
    termios.tcsetattr(fd, termios.TCSANOW, settings)
else:
    os.kill(os.getpid(), signal.SIGSTOP)
open('resumed', 'w').close()
'''

READER = '''import os, signal, sys
signal.alarm(20)
signal.signal(signal.SIGTTOU, signal.SIG_IGN)
with open('reader.tmp', 'w') as f:
    f.write(str(os.getpid()))
os.rename('reader.tmp', 'reader.pid')
sys.stdin.read()
'''

# A grandchild in its own session keeps the capture pipes beyond group signals.
DETACH = PARTIAL + '''mode = sys.argv[1] if sys.argv[1:] else 'both'
signal.alarm(20)
with open('direct', 'w') as f:
    f.write(str(os.getpid()))
if os.fork() == 0:
    os.setsid()
    signal.alarm(20)
    null = os.open(os.devnull, os.O_WRONLY)
    if mode == 'stdout':
        os.dup2(null, 2)
    if mode == 'stderr':
        os.dup2(null, 1)
    partial(mode)
    with open('holder.tmp', 'w') as f:
        f.write(str(os.getpid()))
    os.rename('holder.tmp', 'holder')
    time.sleep(20)
os._exit(0)
'''


def environment(home):
    return dict(os.environ, HOME=home, TERM='xterm-256color', RUSH_NO_PREVIEW='1')


def dispositions(quit_action=signal.SIG_DFL):
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    signal.signal(signal.SIGTTOU, signal.SIG_DFL)
    signal.signal(signal.SIGQUIT, quit_action)


def wait_until(ready):
    deadline = time.monotonic() + 5
    while not ready():
        assert time.monotonic() < deadline, 'timeout'
        time.sleep(0.01)


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


def exited(pid):
    # A zombie has exited too, even if its parent has not reaped it yet.
    state = subprocess.run(['ps', '-o', 'stat=', '-p', str(pid)],
                           capture_output=True, text=True, timeout=5).stdout.strip()
    return not state or state.startswith('Z')


def partial_record(mode):
    # What PARTIAL records when every held stream is a capture pipe.
    return ' '.join(f'{name}={len(name) + 8}:True'
                    for name in ('stdout', 'stderr') if mode in (name, 'both'))


def script(home, source, setup=dispositions):
    (Path(home) / 'script.rush').write_text(source)
    with open(Path(home) / 'log', 'wb') as log:
        return subprocess.Popen(
            [RUSH, 'script.rush'], cwd=home, env=environment(home),
            stdin=subprocess.DEVNULL, stdout=log, stderr=log,
            start_new_session=True, preexec_fn=setup)


def stop(process):
    # Popen signals only an unreaped child. Fixtures have their own alarms.
    process.kill()
    process.wait(timeout=5)


def interrupted_capture(prefix, mode, timing, unread_stdin=False, delay=0):
    with tempfile.TemporaryDirectory(prefix='rush-signals-') as home:
        root = Path(home)
        (root / 'holder.py').write_text(HOLDER)
        setup, stdin = '', ''
        if unread_stdin:
            (root / 'blob').write_bytes(b'x' * (1 << 20))
            setup, stdin = 'let big = cat blob\n', ' <<< $big.stdout'
        command = f'{prefix} env {PYTHON} holder.py {mode} {timing}{stdin}'
        process = script(home, f'{setup}{command}\nprintf next > next\n')
        holder = None
        try:
            wait_until((root / 'holder').exists)
            holder = int((root / 'holder').read_text())
            wrote = (root / 'partial').read_text()
            # The pipe check applies to `let`, which captures both streams.
            if prefix == 'let result =':
                assert wrote == partial_record(mode), wrote
            gone = None
            if timing == 'exited':
                direct = int((root / 'direct').read_text())
                wait_until(lambda: not alive(direct))
                gone = time.monotonic()
                time.sleep(delay)
            assert process.poll() is None and alive(holder), 'capture ended early'
            started = time.monotonic()
            os.killpg(process.pid, signal.SIGINT)
            code = process.wait(timeout=3)
            elapsed = time.monotonic() - started
            after = '' if gone is None else f' {started - gone:.3f}s after direct exit'
            print(f'SIGINT{after} -> return {elapsed:.3f}s ({code}): '
                  f'{prefix} {mode} {timing}, wrote {wrote}')
            assert code == 130, (prefix, mode, timing, code, (root / 'log').read_bytes())
            assert not (root / 'next').exists(), 'script continued'
            assert alive(holder), 'shell killed a descendant'
        finally:
            stop(process)
            if holder is not None and alive(holder):
                os.kill(holder, signal.SIGKILL)


def delayed_capture(mode, pin):
    with tempfile.TemporaryDirectory(prefix='rush-signals-') as home:
        root = Path(home)
        (root / 'holder.py').write_text(HOLDER)
        command = f'env {PYTHON} holder.py {mode} late'
        if pin:
            source = f'pin data {command}\nprintf %s @data > out\n'
        else:
            source = (f'let result = {command}\nlet text = result.text()\n'
                      'printf %s $text > out\ncat <<< $result.stderr > err\n')
        process = script(home, source)
        try:
            assert process.wait(timeout=5) == 0, (root / 'log').read_bytes()
            expected = b'early-' if mode == 'stderr' else b'early-late-out'
            assert (root / 'out').read_bytes() == expected
            if mode != 'stdout':
                errors = root / ('log' if pin else 'err')
                assert b'late-err' in errors.read_bytes()
        finally:
            stop(process)


def low_descriptors():
    dispositions()
    _, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    resource.setrlimit(resource.RLIMIT_NOFILE, (48, hard))


def unawaited_spawns():
    # Finished captures must not retain descriptors until they are awaited.
    # The pauses keep jobs from overlapping under the low limit.
    spawns = ''.join(f'let t{i} = spawn true\nsleep 0.1\n' for i in range(48))
    awaits = ''.join(f'let r{i} = await t{i}\n' for i in range(48))
    with tempfile.TemporaryDirectory(prefix='rush-signals-') as home:
        root = Path(home)
        source = f'{spawns}{awaits}printf done > done\n'
        process = script(home, source, setup=low_descriptors)
        try:
            assert process.wait(timeout=30) == 0, (root / 'log').read_bytes()
            assert (root / 'done').exists(), (root / 'log').read_bytes()
        finally:
            stop(process)


def require_guard():
    if sys.platform == 'darwin' and not quit_guard.arm():
        raise RuntimeError('refusing SIGQUIT: not inside a guarded run')


def require_armed(root, report):
    # The signal target itself must have proved its inherited recipient.
    if sys.platform == 'darwin' and not (root / f'{report}.armed').exists():
        raise RuntimeError(f'refusing SIGQUIT: {report} is unguarded')


def noninteractive_quit():
    with tempfile.TemporaryDirectory(prefix='rush-signals-') as home:
        root = Path(home)
        (root / 'sleeper.py').write_text(SLEEPER)
        process = script(home, f'env {PYTHON} sleeper.py never report\nprintf next > next\n')
        try:
            wait_until((root / 'report').exists)
            assert (root / 'report').read_text() == '0'
            require_armed(root, 'report')
            os.killpg(process.pid, signal.SIGQUIT)
            assert process.wait(timeout=3) == -signal.SIGQUIT
            assert not (root / 'next').exists()
        finally:
            stop(process)


def session(files, check, expected=0, quit_action=signal.SIG_DFL):
    with tempfile.TemporaryDirectory(prefix='rush-signals-') as home:
        for name, source in files.items():
            (Path(home) / name).write_text(source)
        pid, fd = os.forkpty()
        if not pid:
            os.chdir(home)
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 32, 120, 0, 0))
            dispositions(quit_action)
            os.execve(RUSH, ['rush'], environment(home))
        pending = b''

        def until(token):
            nonlocal pending
            deadline = time.monotonic() + 5
            while token not in pending:
                remaining = deadline - time.monotonic()
                assert remaining > 0 and select.select([fd], [], [], remaining)[0], pending
                chunk = os.read(fd, 4096)
                assert chunk, pending
                pending += chunk
                if b'\x1b[6n' in pending:
                    os.write(fd, b'\x1b[1;1R')
                    pending = pending.replace(b'\x1b[6n', b'')
            data, _, pending = pending.partition(token)
            return data

        def send(line):
            os.write(fd, line.encode() + b'\r')
            until(b'\x1b[?2004l')
            until(b'\r\n')

        def command(line):
            send(line)
            return until(b'%> ').decode(errors='replace')

        try:
            until(b'%> ')
            assert os.tcgetpgrp(fd) == pid
            check(Path(home), fd, pid, send, command, until)
            deadline = time.monotonic() + 5
            while True:
                done, status = os.waitpid(pid, os.WNOHANG)
                if done:
                    break
                assert time.monotonic() < deadline, 'shell did not exit'
                # Drain the PTY so that closing the session cannot block.
                if select.select([fd], [], [], 0.01)[0]:
                    try:
                        os.read(fd, 4096)
                    except OSError:
                        time.sleep(0.01)
            pid = None
            assert os.waitstatus_to_exitcode(status) == expected, status
        finally:
            # Only kill the unreaped shell; close before reaping so exit cannot block.
            if pid is not None:
                os.kill(pid, signal.SIGKILL)
            os.close(fd)
            if pid is not None:
                os.waitpid(pid, 0)


def start_job(command, release):
    out = command(f'{PYTHON} sleeper.py {release} {release}.report &')
    number, group = re.search(r'\[(\d+)\] (\d+)', out).groups()
    return number, group.encode()


def enter_wait(fd, shell, send, until, job, suffix='', prefix=''):
    number, group = job
    send(f'{prefix}jobs && wait %{number}{suffix}')
    until(b'Running ' + group)
    until(b'\r\n')
    # The beacon precedes wait, which prints nothing: give it time to block.
    time.sleep(0.2)
    assert os.tcgetpgrp(fd) == shell


def interrupt_wait(fd, shell, send, until, job, key, suffix=''):
    enter_wait(fd, shell, send, until, job, suffix)
    os.write(fd, key)


def wait_survives(root, fd, shell, send, command, until):
    (root / 'release').touch()
    command(f'{PYTHON} sleeper.py release foreground')
    assert (root / 'foreground').read_text() == '0'
    # A real Ctrl+backslash kills the foreground driver and returns the terminal.
    send(f'{PYTHON} sleeper.py never driver')
    wait_until((root / 'driver').exists)
    assert (root / 'driver').read_text() == '0'
    require_armed(root, 'driver')
    driver = int((root / 'driver.group').read_text())
    wait_until(lambda: os.tcgetpgrp(fd) == driver)
    assert driver != shell
    os.write(fd, b'\x1c')
    until(b'%> ')
    assert os.tcgetpgrp(fd) == shell and not alive(driver)
    job = start_job(command, 'gate')
    for key in (b'\x1c', b'\x03', b'\x1c'):
        interrupt_wait(fd, shell, send, until, job, key)
        until(b'%> ')
        assert f'[{job[0]}] Running' in command('jobs')
    wait_until((root / 'gate.report').exists)
    assert (root / 'gate.report').read_text() == '0'
    (root / 'gate').touch()
    command(f'wait {job[0]}')
    assert 'sleeper' not in command('jobs')
    # A SIGQUIT received earlier in the same evaluation must not interrupt wait.
    job = start_job(command, 'stale')
    enter_wait(fd, shell, send, until, job, ' && printf ok > waited',
               prefix=f'env kill -QUIT {shell} && ')
    (root / 'stale').touch()
    until(b'%> ')
    assert (root / 'waited').read_text() == 'ok'
    # `||` continues after the interrupted wait; exit reports its exact status.
    job = start_job(command, 'never')
    interrupt_wait(fd, shell, send, until, job, b'\x1c', ' || exit')


def wait_interrupted(root, fd, shell, send, command, until):
    job = start_job(command, 'never')
    interrupt_wait(fd, shell, send, until, job, b'\x03')
    until(b'%> ')
    assert os.tcgetpgrp(fd) == shell
    # Exit with Ctrl+C's status; wait_survives covers job survival.
    send('exit')


def inherited_ignore(root, fd, shell, send, command, until):
    (root / 'release').touch()
    command(f'{PYTHON} sleeper.py release report')
    assert (root / 'report').read_text() == '1'
    send('exit 0')


def default_ttou(root, fd, shell, send, command, until):
    probe = f'{PYTHON} probe.py'
    tty = f'{PYTHON} tty.py'
    command('let text = printf input')
    for line in [
        f'{probe} single',
        f'{probe} p1 | {probe} p2 | {probe} p3',
        f'{probe} r1 > out',
        f'{probe} r2 2> err | {probe} r3 >> out',
        f'{probe} h1 <<< $text.stdout',
        f'{probe} h2 <<< $text.stdout | {probe} h3',
        f'let captured = env {probe} c1 | {probe} c2',
        f'pin saved env {probe} n1',
        f'let task = spawn env {probe} a1',
        'let result = await task',
        # Foreground terminal changes still work after the handoff.
        f'{tty} t1',
        f'{probe} p4 | {tty} t2',
        f'{tty} t3 <<< $text.stdout',
        f'let changed = env {tty} t4',
    ]:
        command(line)
    out = command(f'{probe} b1 | {probe} b2 > out &')
    command('wait ' + re.search(r'\[(\d+)\] \d+', out)[1])
    for name in 'single p1 p2 p3 p4 r1 r2 r3 h1 h2 h3 c1 c2 n1 a1 b1 b2'.split():
        assert (root / name).read_text() == '0', name
    for name in 't1 t2 t3 t4'.split():
        assert (root / name).exists(), name
    # Awaiting a running task hands over the terminal without resuming it.
    command(f'let worker = spawn env {PYTHON} worker.py')
    wait_until((root / 'ready').exists)
    command('let outcome = await worker')
    assert (root / 'continued').read_text() == '0'
    # A background terminal change stops the job; fg resumes it.
    number = re.search(r'\[(\d+)\] \d+', command(f'{tty} t5 &'))[1]
    wait_until(lambda: f'[{number}] Stopped' in command('jobs'))
    assert not (root / 't5').exists()
    command(f'fg {number}')
    assert (root / 't5').exists()
    send('exit 0')


def is_stopped(pid):
    state = subprocess.run(['ps', '-o', 'stat=', '-p', str(pid)],
                           capture_output=True, text=True, timeout=5).stdout
    return state.strip().startswith('T')


def stopped_stage(root, fd, shell, send, command, until):
    def pipeline(mode):
        return f'env {PYTHON} writer.py {mode} | {PYTHON} reader.py'

    def aborted(line):
        out = command(line)
        assert '停止したため' in out, out
        assert os.tcgetpgrp(fd) == shell
        assert not (root / 'resumed').exists(), 'stopped stage was continued'
        for name in ('writer.pid', 'reader.pid'):
            pid = int((root / name).read_text())
            wait_until(lambda: not alive(pid))
            (root / name).unlink()

    command('let work = spawn ' + pipeline('tty'))
    wait_until((root / 'writer.pid').exists)
    writer = int((root / 'writer.pid').read_text())
    wait_until(lambda: is_stopped(writer))
    aborted('let first = await work')
    aborted('let second = ' + pipeline('stop'))
    send('exit 0')


def detached_holders():
    holders = []

    def check(root, fd, shell, send, command, until):
        def started():
            wait_until((root / 'holder').exists)
            holders.append(int((root / 'holder').read_text()))
            (root / 'holder').unlink()

        def interrupt():
            wait_until(lambda: os.tcgetpgrp(fd) != shell)
            os.write(fd, b'\x03')
            until(b'%> ')
            assert os.tcgetpgrp(fd) == shell
            assert alive(holders[-1]), 'shell killed a detached holder'

        send(f'let first = env {PYTHON} detach.py')
        started()
        interrupt()
        command(f'let left = spawn env {PYTHON} detach.py')
        started()
        command(f'let task = spawn env {PYTHON} detach.py')
        started()
        send('let second = await task')
        interrupt()
        # Shutdown cancels the unawaited capture despite its holder.
        send('exit')

    try:
        session({'detach.py': DETACH}, check, expected=130)
    finally:
        for holder in holders:
            if alive(holder):
                os.kill(holder, signal.SIGKILL)


def interrupted_reassignment(mode, delay):
    holders = []

    def check(root, fd, shell, send, command, until):
        command('let prior = printf original')
        send(f'let prior = env {PYTHON} detach.py {mode}')
        wait_until((root / 'holder').exists)
        holders.append(int((root / 'holder').read_text()))
        wrote = (root / 'partial').read_text()
        assert wrote == partial_record(mode), wrote
        direct = int((root / 'direct').read_text())
        wait_until(lambda: exited(direct))
        gone = time.monotonic()
        time.sleep(delay)
        assert alive(holders[0]), 'holder died before Ctrl+C'
        started = time.monotonic()
        os.write(fd, b'\x03')
        until(b'%> ')
        elapsed = time.monotonic() - started
        assert elapsed < 3, elapsed
        assert os.tcgetpgrp(fd) == shell
        assert alive(holders[0]), 'shell killed a detached holder'
        command('cat <<< $prior.stdout > verified')
        assert (root / 'verified').read_bytes() == b'original'
        print(f'Ctrl+C {started - gone:.3f}s after direct exit -> prompt {elapsed:.3f}s: '
              f'reassignment {mode}, wrote {wrote}, previous value kept')
        send('exit 0')

    try:
        session({'detach.py': DETACH}, check)
    finally:
        for holder in holders:
            if alive(holder):
                os.kill(holder, signal.SIGKILL)
            wait_until(lambda: exited(holder))


def tty_quit():
    session({'sleeper.py': SLEEPER}, wait_survives, expected=131)


# Each scenario and its intentional SIGQUIT deaths: noninteractive rush and its
# group member, then only the foreground driver.
QUIT_SCENARIOS = {'quit-script': (noninteractive_quit, 2), 'quit-tty': (tty_quit, 1)}


if __name__ == '__main__':
    if sys.argv[1:]:
        if len(sys.argv) != 2 or sys.argv[1] not in QUIT_SCENARIOS:
            sys.exit('usage: signals_pty.py')
        # On macOS, direct invocation stops here, before any fatal scenario.
        require_guard()
        QUIT_SCENARIOS[sys.argv[1]][0]()
        sys.exit()
    for mode in ('stdout', 'stderr', 'both'):
        for delay in (0.05, 0.40):
            interrupted_capture('let result =', mode, 'exited', delay=delay)
        interrupted_capture('let result =', mode, 'alive')
        delayed_capture(mode, True)
        delayed_capture(mode, False)
    interrupted_capture('pin data', 'both', 'exited')
    interrupted_capture('let result =', 'both', 'exited', unread_stdin=True)
    print('PASS: interrupted captures return 130; delayed output is preserved')
    unawaited_spawns()
    print('PASS: finished captures release descriptors before await')
    for name, (scenario, deaths) in QUIT_SCENARIOS.items():
        if sys.platform == 'darwin':
            # Only this short-lived runner's tree gets the recipient. A failed
            # run raises, so no later fatal scenario starts.
            quit_guard.run(deaths, [sys.executable, __file__, name])
        else:
            scenario()
    session({'sleeper.py': SLEEPER}, wait_interrupted, expected=130)
    session({'sleeper.py': SLEEPER}, inherited_ignore, quit_action=signal.SIG_IGN)
    print('PASS: interactive wait survives SIGQUIT and SIGINT; dispositions are preserved')
    session({'probe.py': PROBE, 'tty.py': TTY, 'worker.py': WORKER}, default_ttou)
    print('PASS: children get default SIGTTOU and keep job control')
    session({'writer.py': WRITER, 'reader.py': READER}, stopped_stage)
    detached_holders()
    print('PASS: stopped stages and detached holders do not strand captures')
    for mode in ('stdout', 'stderr', 'both'):
        for delay in (0.05, 0.40):
            interrupted_reassignment(mode, delay)
    print('PASS: interrupted reassignment keeps the previous value')
