"""Run after cargo build. Exercise kernel job control on a controlling terminal."""
import errno
import fcntl
import os
from pathlib import Path
import re
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time


RUSH = Path('target/debug/rush').resolve()


def session(home, check, parent=False):
    pid, fd = os.forkpty()
    if not pid:
        os.chdir(home)
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 32, 120, 0, 0))
        env = dict(os.environ, TERM='xterm-256color', HOME=home, PS1='parent%> ',
                   RUSH_BINARY=str(RUSH), PROMPT_COMMAND='')
        if parent:
            os.execve('/bin/bash', ['bash', '--noprofile', '--norc', '-i'], env)
        os.execve(RUSH, ['rush'], env)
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

    def command(line, prompt=True, *, include_interleaved=False):
        os.write(fd, line.encode() + b'\r')
        # Hints may wrap across rows. Wait for the editor to leave paste mode,
        # not the first newline or a prompt embedded in a partial repaint.
        before = b''
        if not parent:
            before = until(b'\x1b[?2004l')
        before += until(b'\r\n')
        if prompt:
            output = until(b'%> ')
            if include_interleaved:
                # A background writer can print after the previous prompt,
                # including while this line is being edited. Keep those bytes.
                output = before + output
            if parent:
                # Bash 5 emits these even for a new, isolated interactive shell.
                output = output.replace(b'\x1b[?2004l\r', b'').replace(b'\x1b[?2004h', b'')
            return output.decode()

    try:
        until(b'%> ')
        check(fd, command, until)
        command('exit 0', False)
        try:
            while select.select([fd], [], [], 5)[0]:
                if not os.read(fd, 4096):
                    break
            else:
                raise TimeoutError('exit')
        except OSError as error:
            if error.errno != errno.EIO:
                raise
        _, status = os.waitpid(pid, 0)
        pid = None
        assert status == 0
    finally:
        os.close(fd)
        if pid is not None:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)


def jobs(fd, command, until):
    # Check that a background job can be waited for after the prompt returns.
    out = command('sleep 0.1 &')
    child = int(re.search(r'\[1\] (\d+)', out)[1])
    assert 'sleep 0.1' in command('jobs')
    command('wait 1')
    assert 'sleep' not in command('jobs')
    try:
        os.kill(child, 0)
    except ProcessLookupError:
        pass
    else:
        raise AssertionError('unreaped child')

    # A terminal reader may fail with EINTR on macOS when resumed in the
    # background. Use a non-reading process, and signal readiness via the pipe.
    command(f"'{sys.executable}' -u worker.py | cat", False)
    until(b'terminal-ready\r\n')
    os.write(fd, b'\x1a')
    until(b'%> ')
    assert '[2] Stopped' in command('jobs')
    if 'resumed' not in command('bg 2'):
        until(b'resumed\r\n')
    assert '[2] Running' in command('jobs')
    command('fg %2', False)
    until(b'resumed\r\n')
    os.write(fd, b'\x03')
    until(b'%> ')
    assert 'cat' not in command('jobs')
    assert 'alive' in command('echo alive')
    print('PASS: & jobs wait reaping, Ctrl-Z bg fg Ctrl-C and terminal recovery')


def interrupt_wait(fd, command, until):
    command("let saved = 'session-intact'")
    for number, suffix in enumerate(['', ' | cat'], 1):
        started = command(f'cat < fifo{suffix} &')
        child = int(re.search(rf'\[{number}\] (\d+)', started)[1])
        assert 'unknown job' in command('wait 99')
        # jobs is a builtin: the shell owns the terminal throughout this line.
        command(f'jobs && wait %{number}', False)
        until(b'Running ' + str(child).encode())
        os.write(fd, b'\x03')
        assert '💀' in until(b'%> ').decode()
        assert 'session-intact' in command('echo $saved')
        assert f'[{number}] Running {child}' in command('jobs')
        output = command('printf released > fifo')
        # The wait line itself contains no output marker. Do not count the
        # writer's echoed input as evidence of the reader's successful write.
        output += command(f'wait {number}', include_interleaved=True)
        assert 'released' in output, (number, output[-500:])
        assert 'fifo' not in command('jobs')
    print('PASS: Ctrl-C interrupts wait only; session, job and subsequent wait survive')


def parent_ownership(fd, command, until):
    # Bash job control puts the script in a separate group, retaining its tty stdin
    # unless redirected. The probe observes the owner via stderr even with null stdin.
    command('set +H')  # no history expansion of $! in the interactive parent
    owner = int(command('echo $$').splitlines()[0])
    for mode, redirection in [('background', ''), ('unknown', ' < /dev/null')]:
        command(f'"$RUSH_BINARY" owner.rush{redirection} &', False)
        until(b'parent%> ')
        report = until(b'probe-ready\r\n')
        assert f'{mode}:{owner}:'.encode() in report, report
        assert 'parent-input' in command('echo parent-input')
        command('printf go > gate')
        done = command('wait "$!" && echo parent-done')
        assert 'parent-done' in done and 'Traceback' not in done, done
    # With a matching foreground group, verify that a script can really read stdin.
    command('"$RUSH_BINARY" owner.rush', False)
    until(b'foreground:probe-ready\r\n')
    os.write(fd, b'owned\r')
    until(b'accepted:owned\r\n')
    until(b'parent%> ')
    assert 'parent-restored' in command('echo parent-restored')
    print('PASS: foreground script reads stdin; background and null-stdin preserve Bash tty')


def script_jobs(home, parent, background, pipeline, finish, suspend=True):
    # Each outer shell has its own job table, so the script is always job 1.
    marker = Path(home) / 'advanced'
    marker.unlink(missing_ok=True)
    (Path(home) / 'slow.rush').write_text(
        f"{pipeline.format(python=sys.executable)}\nprintf advanced > advanced\n"
    )

    def check(fd, command, until):
        line = f"'{RUSH}' slow.rush"
        command(line + (' &' if background else ''), False)
        if background:
            until(b'%> ')
        until(b'worker-pid:')
        worker = int(until(b'\r\n'))
        try:
            # A running job resumed with fg need not receive SIGCONT from Bash.
            # The worker reports tty ownership independently of its standard input.
            if background:
                command('fg %1', False)
            until(b'worker-foreground\r\n')
            if suspend:
                os.write(fd, b'\x1a')
                until(b'%> ')
                assert 'Stopped' in command('jobs')
                if sys.platform == 'linux':
                    # Minimal Linux images often do not include procps.
                    state = Path(f'/proc/{worker}/stat').read_text().rsplit(')', 1)[1].split()[0]
                else:
                    state = subprocess.check_output(['ps', '-o', 'stat=', '-p', str(worker)], text=True)
                assert 'T' in state, state
                assert not marker.exists(), 'next statement ran during suspension'
                command('fg %1', False)
                until(b'worker-resumed\r\n')
                assert not marker.exists(), 'script advanced before the resumed worker finished'
            if finish:
                os.kill(worker, signal.SIGUSR1)
            else:
                os.write(fd, b'\x03')
            prompt = until(b'%> ')
            if parent:
                assert command('echo $?').splitlines()[0] == ('0' if finish else '130')
            else:
                assert ('🙂' if finish else '💀') in prompt.decode()
            assert 'slow.rush' not in command('jobs')
            assert marker.exists() == finish, 'unexpected script continuation'
            assert 'input-restored' in command('echo input-restored')
            try:
                os.kill(worker, 0)
            except ProcessLookupError:
                worker = None
            else:
                raise AssertionError('script left worker alive or unreaped')
        finally:
            if worker is not None:
                try:
                    os.kill(worker, signal.SIGKILL)
                except ProcessLookupError:
                    pass

    session(home, check, parent=parent)


def nested_scripts(home):
    (Path(home) / 'slow.py').write_text('''import os, signal, time
signal.alarm(10)
tty = os.open('/dev/tty', os.O_RDWR)
def notice(msg):
    os.write(tty, (msg + '\\n').encode())
signal.signal(signal.SIGINT, signal.SIG_DFL)
signal.signal(signal.SIGUSR1, lambda *_: os._exit(0))
notice(f'worker-pid:{os.getpid()}')
while os.tcgetpgrp(tty) != os.getpgrp():
    time.sleep(0.005)
signal.signal(signal.SIGCONT, lambda *_: notice('worker-resumed'))
notice('worker-foreground')
while True:
    signal.pause()
''')
    single = "env '{python}' -u slow.py"
    for parent, background, pipeline, finish in [
        (False, True, single, False),
        (False, False, single + ' | cat | cat', True),
        (True, True, single + ' | cat', False),
        (True, False, 'let result = ' + single, False),
        (False, False, single, False),
        (False, True, 'pin nested ' + single, True),
    ]:
        script_jobs(home, parent, background, pipeline, finish)
    script_jobs(home, False, True, single, finish=False, suspend=False)
    print('PASS: nested rush under rush/Bash, stop blocks next statement, fg, interrupt and reap')


def fifos(fd, command, until):
    # No writer exists until after the prompt returns. Each read has a deadline.
    assert '[1]' in command('cat < fifo > result &')
    command('printf background > fifo')
    command('wait 1')
    assert 'background' in command('cat result')
    command('let reader = spawn cat < fifo')
    command('printf async > fifo')
    command('let data = await reader')
    command('let text = data.text()')
    assert 'async' in command('echo $text')
    command('let blocked = spawn cat < fifo')
    command('let stopped = cancel blocked')
    assert '137' in command('echo $stopped.status')
    command('let writer = spawn printf output > fifo')
    assert 'output' in command('cat < fifo')
    command('await writer')
    print('PASS: FIFO reader &, spawn input/output, wait, cancel and prompt recovery')


def readers(fd, command, until):
    # Fail if the very first user-space action sees a background process group.
    for number, suffix in enumerate(['', ' | cat | cat'], 1):
        command(f"'{sys.executable}' -u reader.py{suffix}", False)
        until(b'foreground-ready\r\n')
        os.write(fd, b'first\r')
        until(b'read:first\r\n')
        os.write(fd, b'\x1a')
        until(b'%> ')
        assert f'[{number}] Stopped' in command('jobs')
        command(f'fg {number}', False)
        until(b'reading-again\r\n')
        os.write(fd, b'second\r')
        until(b'read:second\r\n')
        os.write(fd, b'\x04')
        until(b'%> ')
        assert 'reader.py' not in command('jobs')
        assert 'after-reader' in command('echo after-reader')
    print('PASS: foreground stdin before/after Ctrl-Z and fg, single and three stages')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-jobs-') as home:
        (Path(home) / 'worker.py').write_text(
            "import signal\nsignal.signal(signal.SIGCONT, lambda *_: print('resumed'))\n"
            "print('terminal-ready')\nwhile True: signal.pause()\n"
        )
        session(home, jobs)
        (Path(home) / 'reader.py').write_text(
            "import os, signal, sys\n"
            "assert os.tcgetpgrp(0) == os.getpgrp()\n"
            "signal.signal(signal.SIGCONT, lambda *_: print('reading-again'))\n"
            "print('foreground-ready')\n"
            "for line in sys.stdin: print('read:' + line.strip())\n"
        )
        session(home, readers)
        os.mkfifo(Path(home)/'fifo')
        session(home, fifos)
        session(home, interrupt_wait)
        os.mkfifo(Path(home) / 'gate')
        (Path(home) / 'owner.rush').write_text(
            f"let result = printf captured\n'{sys.executable}' -u owner.py\n"
        )
        (Path(home) / 'owner.py').write_text(
            "import os\n"
            "owner = os.tcgetpgrp(2)\n"
            "if owner == os.getpgrp():\n"
            "    print('foreground:probe-ready')\n"
            "    print('accepted:' + input())\n"
            "else:\n"
            "    mode = 'background' if os.isatty(0) else 'unknown'\n"
            "    print(f'{mode}:{owner}:probe-ready')\n"
            "    assert open('gate').read() == 'go'\n"
            "    assert os.tcgetpgrp(2) == owner\n"
        )
        session(home, parent_ownership, parent=True)
        nested_scripts(home)
    assert not Path(home).exists()
