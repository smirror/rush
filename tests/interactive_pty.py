"""Phase 9: only isolated interactive settings, history and repositories."""
import os
import fcntl
import struct
import termios
import time
from pathlib import Path
import tempfile
import subprocess
from jobs_pty import session


def search(home):
    root = Path(home)
    (root / '.rush_history').write_text('#V2\necho token-older\necho token-newer\ntouch marker\n')
    (root / 'Winter Sun | Moon').write_text('matched-file\n')
    from workspace_pty import PNG
    (root / '--clipboard').write_bytes(PNG)
    (root / '-rf').write_text('literal option file')
    (root / '2').write_bytes(b'file argument\x00bytes\n')
    (root / '.rushrc').write_text("alias printunique='echo alias-ok'\n")

    def check(fd, command, until):
        os.write(fd, b'\x12mark')
        until(b'touch marker')
        assert not (root / 'marker').exists()
        os.write(fd, b'\x07\x12absent-xyz')
        until(b'failed reverse-i-search')
        os.write(fd, b'\x07\x12token-')
        until(b'echo token-newer')
        os.write(fd, b'\x12')
        until(b'echo token-older')
        assert 'token-older' in command('\x05')
        assert not (root / 'marker').exists()
        assert 'matched-file' in command('cat ,wsm\t')
        assert 'alias-ok' in command(',prtuq\t')
        os.write(fd, b'image test ,clp\t')
        until(b'image test ./--clipboard')  # never submit an unprotected flag
        assert 'PNG 1x1' in command('')
        assert 'identical' in command('cmp ./--clipboard @file:test && echo identical')
        assert 'literal option file' in command('cat ,rf\t')
        for operator in ['>', '>>']:
            suffix = operator + 'out'
            os.write(fd, b'cat ,2' + suffix.encode() + b'\x02' * len(suffix) + b'\t')
            until(b'cat ./2' + suffix.encode())
            output = command('\x05')
            assert 'file argument' not in output and 'cat:' not in output, repr(output[-100:])
            assert (root / 'out').read_bytes() == (root / '2').read_bytes() * len(operator)
        assert 'file argument' in command('cat 2 2>errors')
        assert (root / 'errors').read_bytes() == b''
        os.write(fd,b'rm ,rf\t')
        until(b'rm ./-rf')
        command('\x15echo cancelled')
        assert (root / '-rf').read_text() == 'literal option file'
        assert ',wsm' in command("echo ',wsm'")
        assert ',missing' in command('echo ,missing\t')
    session(home, check)
    print('PASS: Ctrl+R matches, next, cancel, miss and accept; fuzzy file and alias Tab')


def home_tab(home):
    root = Path(home)
    work = root / 'work'
    local = work / '~'
    local.mkdir(parents=True)
    name = 'sample | file'
    (root / name).write_text('home-content\n')
    (local / name).write_text('local-content\n')
    (work / 'second home').mkdir()
    (work / 'second home' / 'other file').write_text('session-content\n')

    def check(fd, command, until):
        command('cd work')
        assert 'home-content' in command('cat ~/sa\t')
        assert 'local-content' in command('cat ./~/sa\t')
        assert 'local-content' in command('cat ~\tsa\t')
        command('echo redirected >~/sa\t')
        assert (local / name).read_text() == 'redirected\n'
        assert (root / name).read_text() == 'home-content\n'
        command("export HOME 'second home'")
        assert 'session-content' in command('cat ~/ot\t')
        for setting in ['export HOME missing', "export HOME ''", 'unset HOME']:
            command(setting)
            # The suffix proves Tab left the prefix untouched, before execution.
            os.write(fd, b'cat ~/sa\tXYZ')
            until(b'cat ~/saXYZ')
            command('\x15echo cancelled')
    session(home, check)
    print('PASS: explicit ~/ Tab uses session HOME; local paths and redirects stay literal')


def expression_paths(home):
    root=Path(home)
    (root/'victim').write_bytes(b'original')
    cases=[('vtxt','victim).text()',r'victim\).text\(\)'),
           ('rjs','report).json()',r'report\).json\(\)'),
           ('pln','plain','plain')]
    for _,name,_ in cases:
        (root/name).write_bytes(b'untouched')

    def check(fd,command,until):
        for i,(query,name,escaped) in enumerate(cases):
            prefix=f'let result{i} = (echo data >'
            os.write(fd,(prefix+','+query+'\t').encode())
            until((prefix+escaped).encode())
            assert (root/name).read_bytes()==b'untouched'
            assert (root/'victim').read_bytes()==b'original'
            command(').text()')
            assert (root/name).read_bytes()==b'data\n',name
            assert (root/'victim').read_bytes()==b'original'
            assert not (root/'report').exists()
    session(home,check)
    print('PASS: expression Tab preserves literal parentheses, exact redirect and existing sibling')


def multiline_tab(home):
    root = Path(home)
    source = root / 'Winter Sun | Moon'
    source.write_bytes(b'multiline completion\n')
    target = root / 'result).text()'
    sibling = root / 'result'
    target.write_bytes(b'untouched')
    sibling.write_bytes(b'original')

    def check(fd, command, until):
        for prior in ['echo one', 'let first = (echo 猫).text()']:
            os.write(fd, (prior + '\ncat ,wsm\t').encode())
            until(rb'cat Winter\ Sun\ \|\ Moon')
            output = command('')
            assert 'multiline completion' in output, repr(output[-120:])
            if prior.startswith('echo'):
                assert 'one' in output
            else:
                assert '猫' in command('echo $first')
        os.write(fd, b'echo first\necho exact >,rtxt\t')
        until(rb'echo exact >result\).text\(\)')
        assert target.read_bytes() == b'untouched'
        assert 'first' in command('')
        assert target.read_bytes() == b'exact\n'
        assert sibling.read_bytes() == b'original'
        for quote in ["'", '"']:
            # A Tab with no candidates must not add the first command name.
            output = command(f'echo before\nlet quoted = {quote}abc\txyz{quote}\necho $quoted')
            assert 'abcxyz\r\n' in output, repr(output[-180:])
        output = command('let after = (echo unchanged).text()\t\necho $after')
        assert 'unchanged\r\n' in output, repr(output[-180:])
        assert 'unknown' in command('echo first\necho ,unknown\t')
    session(home, check)
    print('PASS: multiline Tab uses the cursor line; redirects and quoted values remain literal')


def navigation(home):
    root = Path(home)
    repo = root / 'repo'
    repo.mkdir()
    (root / 'gone').mkdir()
    (root / '.rushrc').write_text("prompt 'okay%> ' 'oops%> '\n")
    env = dict(HOME=home, GIT_CONFIG_NOSYSTEM='1', PATH='/usr/bin:/bin')

    def git(*args, data=None):
        return subprocess.check_output(['/usr/bin/git', *args], cwd=repo, env=env, input=data)

    git('init', '-q', '-b', 'topic')

    def check(fd, command, until):
        assert '[topic' not in command('gitprompt on')
        assert '[topic] okay' in command('cd repo')
        (repo / 'dirty').touch()
        os.write(fd, b'echo draft')
        assert b'[topic*]' not in until(b'draft')
        assert '[topic*] okay' in command('')
        assert '[topic' not in command('jump 1')
        assert 'repo' in command('dirs')
        assert '[topic*]' in command('jump repo')
        # Use a single empty blob and many index entries, not thousands of files.
        blob = git('hash-object', '-w', '--stdin', data=b'').strip()
        entries = b''.join(b'100644 ' + blob + b'\t' + b'x' * 180 + str(i).encode() + b'\n'
                           for i in range(4096))
        git('update-index', '--index-info', data=entries)
        size = len(git('status', '--porcelain=v2', '--branch', '--untracked-files=normal',
                       '--ignore-submodules=all', '--no-renames'))
        assert size > 1024 * 1024, size
        start = time.monotonic()
        label = command('echo large')
        elapsed = (time.monotonic() - start) * 1000
        print(f'Git status: {size} bytes, prompt in {elapsed:.1f} ms, dirty={"[topic*] okay" in label}')
        assert '[topic*] okay' in label, repr(label[-100:])
        git('config', 'filter.example.clean', 'cat')
        assert '[topic' not in command('echo filter')
        git('config', '--unset', 'filter.example.clean')
        config = repo / '.git' / 'config'
        saved = config.read_bytes()
        config.write_bytes(saved + b'\n[invalid\n')
        assert '[topic' not in command('echo broken')
        config.write_bytes(saved)
        assert '[topic*] okay' in command('echo restored')
        assert '[topic' not in command('gitprompt off')
        command('cd ../gone')
        command('cd ..')
        (root / 'gone').rmdir()
        assert 'oops' in command('jump 1')
        assert 'gone' in command('dirs')
        assert str(root.resolve()) in command('pwd')
        assert 'oops' in command('jump 0')
    session(home, check)
    print('PASS: Git branch, dirty, outside, prompt coexistence; jump and missing directory')


def editing(home):
    root = Path(home)
    script = root / 'edit.rush'
    script.write_text("echo '犬 | 猫' | cat\necho final\n")
    binary = Path('target/debug/rush').resolve()
    expected = subprocess.check_output([binary, script], cwd=root, text=True,
                                       env=dict(HOME=home, PATH='/usr/bin:/bin'))

    def check(fd, command, until):
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 20, 32, 0, 0))
        os.write(fd, b'touch marker\necho discard')
        until(b'discard')
        assert not (root / 'marker').exists()
        os.write(fd, b'\x03')
        until(b'%> ')
        assert not (root / 'marker').exists()
        command('highlight on')
        os.write(fd, "echo '犬 | 猫' | cat\necho finax".encode())
        data = until(b'finax')
        assert b'\x1b[32m' in data and b'\x1b[35m' in data, data[-120:]
        result = command('\x7fl')
        assert expected in result.replace('\r', ''), result[-120:]
        command('highlight off')
        os.write(fd, b"echo 'plain' | cat")
        assert b'\x1b[32m' not in until(b'| cat')
        command('\x15echo done')
    session(home, check)
    print('PASS: Ctrl+J pending/cancel/edit, 32 columns, Unicode, syntax colors, script equivalence')


def reload_settings(home):
    root = Path(home)
    rc = root / '.rushrc'
    rc.write_text("alias oldname='echo initial'\nexport COLOR=first\n")
    def check(fd, command, until):
        assert 'initial' in command('oldname')
        rc.write_text("alias newname='echo added'\nexport COLOR=second\n")
        command('reload')
        assert 'removed' in command('oldname || echo removed')
        assert 'added second' in command('newname $env.COLOR')
        rc.write_text("alias newname='echo bad'\ntouch marker\n")
        assert '.rushrc:2' in command('reload')
        assert not (root / 'marker').exists()
        rc.rename(root / 'disabled')
        assert '.rushrc' in command('reload')
        assert 'added second' in command('newname $env.COLOR')
        rc.write_text("alias newname='echo recovered'\n")
        command('reload')
        assert 'recovered' in command('newname')
    session(home, check)
    print('PASS: reload applies a full valid snapshot only; missing/broken files preserve state')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-editor-') as home:
        search(home)
    with tempfile.TemporaryDirectory(prefix='rush-home-tab-') as home:
        home_tab(home)
    with tempfile.TemporaryDirectory(prefix='rush-expression-') as home:
        expression_paths(home)
    with tempfile.TemporaryDirectory(prefix='rush-multitab-') as home:
        multiline_tab(home)
    with tempfile.TemporaryDirectory(prefix='rush-nav-') as home:
        navigation(home)
    with tempfile.TemporaryDirectory(prefix='rush-lines-') as home:
        editing(home)
    with tempfile.TemporaryDirectory(prefix='rush-reload-') as home:
        reload_settings(home)
