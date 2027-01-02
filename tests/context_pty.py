"""Exercise Kubernetes prompt and live targets without submitting a cluster command."""
import fcntl
import json
import os
from pathlib import Path
import re
import struct
import tempfile
import termios
from unittest.mock import patch

from jobs_pty import session


MARK = '❯ '.encode()
PROD = 'PROD west (payments)'
DEV = 'dev (default)'
UNKNOWN = '接続先不明'
TARGET = re.compile(r'(?:PROD |k8s )?[^\s()]+ \([^()]*\)|接続先不明')


def config(path, current, contexts):
    # Atomic replacement, as by a different terminal running use-context.
    data = 'apiVersion: v1\nkind: Config\n'
    if current is not None:
        data += f'current-context: {json.dumps(current)}\n'
    data += 'contexts:\n'
    for name, namespace in contexts:
        data += f'- name: {json.dumps(name)}\n  context:\n    cluster: local\n    user: test\n'
        if namespace:
            data += f'    namespace: {json.dumps(namespace)}\n'
    data += '''clusters:
- name: local
  cluster:
    server: https://example.invalid
users:
- name: test
  user:
    token: NEVER_PRINT_TOKEN
    client-certificate-data: TkVWRVJfUFJJTlQ=
    exec:
      apiVersion: client.authentication.k8s.io/v1
      interactiveMode: Never
      command: auth-probe
'''
    tmp = path.with_suffix('.new')
    tmp.write_text(data)
    tmp.replace(path)


def exercise(root):
    tools = root / 'bin'
    tools.mkdir()
    for name in ('kubectl', 'helm', 'k9s', 'auth-probe'):
        probe = tools / name
        probe.write_text('#!/bin/sh\necho "$0" >> "$HOME/launched"\nexit 1\n')
        probe.chmod(0o755)
    kube = root / '.kube' / 'config'
    kube.parent.mkdir()
    contexts = [('dev', None), ('prod-west', 'payments')]
    config(kube, 'dev', contexts)
    config(root / 'other', 'east', [('east', 'reports')])
    user = 'root' if os.geteuid() == 0 else 'deploy'
    host = 'web01'
    env = dict(PATH=f'{tools}:/usr/bin:/bin', NO_COLOR='1', USER=user, LOGNAME=user, HOSTNAME=host,
               SSH_CONNECTION='192.0.2.1 1234 192.0.2.2 22', LANG='C.UTF-8')

    prod_lines = ('pin pods kubectl --context prod-west get pods',
                  'let pods = kubectl --context prod-west get pods',
                  'let x = spawn kubectl --context prod-west get pods',
                  'kubectl --context prod-west exec -it pod -- sh')

    def check(fd, command, until):
        def read(token):
            out = until(token).decode()
            for leak in ('NEVER_PRINT_TOKEN', 'TkVWRVJfUFJJTlQ=', '\x1b]2;injected', '\x1b[35m'):
                assert leak not in out, repr(out)
            return out

        def prompt(target=None):
            out = read(MARK)
            assert '\x1b[0m' not in out and '\r\n\r\n\r\n' not in out, repr(out)
            if target:
                assert out.count(target) == 1, out
            else:
                assert all(s not in out for s in ('PROD ', 'k8s ', DEV, UNKNOWN)), out
            return out

        def enter(line, target=None):
            command(line, False)
            return prompt(target)

        def edit(text, expected):
            # One paste = one complete edit. Stop at the cursor restore, not an
            # earlier prompt or a context name echoed from a command argument.
            os.write(fd, b'\x1b[200~' + text.encode() + b'\x1b[201~')
            read('[未実行] '.encode())
            hint = read(b'\x1b[')
            targets = TARGET.findall(hint)
            if expected and expected not in (UNKNOWN, PROD):
                assert targets in ([expected], ['k8s ' + expected]), (text, hint)
            else:
                assert targets == ([expected] if expected else []), (text, hint)

        def cancel(target=None):
            os.write(fd, b'\x03')
            read(b'\x1b[?2004l')
            return prompt(target)

        first = enter('prompt starship')
        assert f'{user}@{host}' in first, first
        enter("kubeprod 'prod-*'")
        enter("kubealias 'prod-west' 'west'")
        enter('kubeshow always', 'k8s ' + DEV)
        enter('kubeshow auto')
        for line in prod_lines:
            edit(line, PROD)
            cancel()
            edit(line.replace('prod-west', 'dev'), DEV)
            cancel()
            edit('echo ' + line, None)
            cancel()
        for line, target in [('echo kubectl', None), ('helm list', DEV), ('k9s', DEV),
                             ('helm --kube-context prod-west list -A', 'PROD west (all namespaces)'),
                             ('k9s --context prod-west -A', 'PROD west (all namespaces)'),
                             ('kubectl --context prod-west exec -it pod -- kubectl --context dev get pods', PROD),
                             ('pin pods kubectl --context prod-west --context dev get pods', UNKNOWN),
                             ('let pods = kubectl --context prod-west --server https://example.invalid get pods', UNKNOWN),
                             ('kubectl --context prod-west get pods', PROD),
                             ('kubectl --context prod-west get pods -ojson', PROD),
                             ('kubectl --context prod-west get pods -A', 'PROD west (all namespaces)'),
                             ('kubectl --context prod-west get pods -A -n dev -o wide',
                              'PROD west (all namespaces)'),
                             ('kubectl --context=dev -n billing get pods', 'dev (billing)'),
                             ('env KUBECONFIG=other kubectl get pods', 'east (reports)'),
                             ('KUBECONFIG=other kubectl get pods', 'east (reports)'),
                             ('kubectl --kubeconfig other get pods', 'east (reports)'),
                             ('env HOME=other kubectl get pods', UNKNOWN),
                             ('export KUBECONFIG=other && kubectl get pods', UNKNOWN),
                             ('kubectl get pods ...$opts', UNKNOWN),
                             ('kubectl -s https://example.invalid get pods', UNKNOWN),
                             ('KUBECONFIG=absent kubectl get pods', UNKNOWN),
                             ('kubectl --context nowhere get pods', UNKNOWN)]:
            edit(line, target)
            cancel()

        enter("alias k='kubectl --context prod-west'")
        for line in ('k get pods', 'pin pods k get pods', 'let pods = k get pods'):
            edit(line, PROD)
            cancel()
        enter("alias kubectl='kubectl --context prod-west'")
        edit('kubectl get pods', PROD)
        cancel()
        enter('unalias kubectl')
        enter('export HELM_KUBECONTEXT prod-west')
        enter('export HELM_NAMESPACE reports')
        edit('helm list', 'PROD west (reports)')
        cancel()
        enter('unset HELM_KUBECONTEXT')
        enter('unset HELM_NAMESPACE')
        edit('kubectl get', DEV)
        config(kube, 'prod-west', contexts)
        edit(' pods', PROD)
        cancel(PROD)
        edit('kubectl --context dev get pods', DEV)
        cancel(PROD)
        edit('kubectl get', PROD)
        kube.write_text('current-context: prod-west\ncontexts: [broken\n')
        edit(' pods', UNKNOWN)
        cancel(UNKNOWN)
        kube.unlink()
        edit('helm list', UNKNOWN)
        cancel(UNKNOWN)
        config(kube, None, contexts)
        edit('k9s', UNKNOWN)
        cancel(UNKNOWN)
        bad = 'prod-x\x1b]2;injected\x07'
        config(kube, bad, [(bad, 'ns\x1b[35m')])
        command('true', False)
        read(MARK)
        config(kube, 'prod-west', contexts)
        enter('gitprompt off', PROD)
        fixed = command("prompt 'fixed%> ' 'bad%> '")
        assert 'fixed' in fixed and PROD not in fixed, fixed
        (root / '.rushrc').write_text("prompt starship\nkubeprod 'prod-*'\n"
                                     "kubealias 'prod-west' 'west'\nkubeshow always\n")
        enter('reload', PROD)
        config(kube, 'dev', contexts)
        enter('true', 'k8s ' + DEV)
        config(kube, 'prod-west', contexts)
        (root / '日本語').mkdir()
        assert '日本語' in enter('cd 日本語', PROD)
        command('if true {', False)
        assert PROD not in read(b'... ')
        edit('kubectl get pods', None)
        cancel(PROD)
        (root / '日本語' / 'completion-ok').touch()
        for line in ('echo comple\t', '\x1b[A'):
            assert enter(line, PROD).count('completion-ok\r\n') == 1
        for width in (36, 120):
            fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 32, width, 0, 0))
            long = 'q' * 170 + str(width)
            assert enter('echo ' + long, PROD).count(long + '\r\n') == 1
        # Keep the production target intact even if it wraps. Never present a
        # truncated prefix as the actual name in the bounded editor hint.
        name = 'prod-' + '東京' * 70
        config(kube, name, [(name, 'ns')])
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 32, 36, 0, 0))
        enter('true', f'PROD {name} (ns)')
        os.write(fd, b'\x1b[200~kubectl get pods\x1b[201~')
        read(f'[未実行] PROD {name} (ns)'.encode())
        cancel(f'PROD {name} (ns)')
        config(kube, 'prod-west', contexts)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 32, 120, 0, 0))
        reset = command('prompt reset')
        assert 'rush' in reset and PROD not in reset, reset

    def colored_override(fd, command, until):
        # The header has no production label: only the command overrides dev.
        mark = '❯\x1b[0m '.encode()
        name = 'prod-' + '東京' * 70
        config(kube, 'dev', contexts + [(name, 'billing')])
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 32, 36, 0, 0))
        for line in ('prompt starship', "kubeprod 'prod-*'"):
            command(line, False)
            assert b'PROD ' not in until(mark)
        cases = [(line, 'prod-west', 'payments') for line in prod_lines]
        cases.extend([('helm --kube-context prod-west list -A', 'prod-west', 'all namespaces'),
                      ('kubectl --context prod-west get pods -ojson', 'prod-west', 'payments'),
                      ('kubectl --context prod-west get pods -A', 'prod-west', 'all namespaces'),
                      (f'kubectl --context {name} get pods -ojson', name, 'billing')])
        for line, context, namespace in cases:
            os.write(fd, b'\x1b[200~' + line.encode() + b'\x1b[201~')
            until('[未実行] '.encode())
            hint = until(b'\r').decode()
            assert hint.startswith(f'\x1b[1;31mPROD {context} ({namespace})\x1b[0m'), hint
            os.write(fd, b'\x03')
            until(b'\x1b[?2004l')
            assert b'PROD ' not in until(mark)
        command('echo editing-ok', False)
        assert until(mark).count(b'editing-ok\r\n') == 1

    def merged(fd, command, until):
        command('prompt starship', False)
        until(MARK)
        command('kubeshow always', False)
        out = until(MARK).decode()
        assert out.count('k8s shared (first)') == 1 and 'second' not in out, out

    def no_preview(fd, command, until):
        command('prompt starship', False)
        until(MARK)
        command("kubeprod 'prod-*'", False)
        assert b'PROD prod-west (payments)' in until(MARK)
        os.write(fd, b'kubectl --context dev get pods\x03')
        out = until(b'\x1b[?2004l').decode()
        assert '[未実行]' not in out and DEV not in out, out
        until(MARK)

    with patch.dict(os.environ, env, clear=True):
        session(str(root), check)
        (root / '.rushrc').unlink()
        with patch.dict(os.environ, RUSH_NO_PREVIEW='1'):
            session(str(root), no_preview)
        with patch.dict(os.environ):
            del os.environ['NO_COLOR']
            session(str(root), colored_override)
        # First current-context and first definition of each map key win.
        files = [root / name for name in ('a', 'b', 'c')]
        config(files[0], 'shared', [('other', None)])
        config(files[1], 'other', [('shared', 'first')])
        config(files[2], 'other', [('shared', 'second')])
        os.environ['KUBECONFIG'] = os.pathsep.join(map(str, files))
        session(str(root), merged)
    assert not (root / 'launched').exists()
    print('PASS: Kubernetes prompt, live overrides, config changes, reload and editing')


def status_and_jobs(root):
    (root / 'not-executable').write_text('exit 0\n')

    def check(fd, command, until):
        def enter(line):
            command(line, False)
            return until(MARK).decode()

        enter('prompt starship')
        for line, status in [('false', 1), ('./not-executable', 126),
                             ('./not-found', 127)]:
            out = enter(line)
            assert f'✘ {status} ' in out, (line, out)
            if status in (126, 127):
                reason = 'command not found' if status == 127 else 'cannot execute'
                assert f'✘ {status} {reason}' in out, out
                assert reason not in enter(f"sh -c 'exit {status}'")
        for sig, code in [('INT', 130), ('KILL', 137)]:
            out = enter(f"sh -c 'kill -{sig} $$'")
            assert f'✘ {code} SIG{sig}' in out, out
            out = enter(f"sh -c 'exit {code}'")
            assert f'✘ {code} ' in out and 'SIG' not in out, out
        assert 'SIGKILL' not in enter("sh -c 'kill -KILL $$' | true")
        assert '✘ 137 SIGKILL' in enter("true | sh -c 'kill -KILL $$'")
        out = enter("sh -c 'kill -STOP $$; exit 0'")
        assert '✦ stopped:1' in out, out
        assert '✦2 stopped:2' in enter("sh -c 'kill -STOP $$; exit 0'")
        assert '✦ stopped:1' in enter('fg 1')
        assert '✦' not in enter('fg 2')
        out = enter("sh -c 'kill -KILL $$' &")
        job = re.search(r'\[(\d+)\] \d+', out)[1]
        assert '✘ 137 SIGKILL' in enter('wait ' + job)
        assert '✘' not in enter('true')
        enter('let data = printf test')
        command("sh -c 'trap \"\" INT; echo guarded; exec sleep 12' <<< $data.stdout", False)
        until(b'guarded\r\n')
        os.write(fd, b'\x03')
        out = until(MARK).decode()
        assert '✘ 130 SIGINT' in out, out
        assert '✦' in enter('let reader = spawn sleep 15')
        assert '✦' not in enter('let result = cancel reader')

    env = dict(PATH='/usr/bin:/bin', NO_COLOR='1', LANG='C.UTF-8')
    with patch.dict(os.environ, env, clear=True):
        session(str(root), check)
    print('PASS: numeric exits, final-stage signal provenance and stopped jobs')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-context-') as tmp:
        exercise(Path(tmp))
    with tempfile.TemporaryDirectory(prefix='rush-status-') as tmp:
        status_and_jobs(Path(tmp))
