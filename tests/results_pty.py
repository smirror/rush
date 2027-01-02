"""Phase 10: inspect results without changing their streams or status."""
from pathlib import Path
import tempfile
from jobs_pty import session


def timeline(home):
    root = Path(home)
    def check(fd, command, until):
        command("printf 'a\\000b' | cat >data")
        command('false')
        output=command('timeline || echo preserved')
        assert output.index('#1 ok 0') < output.index('#2 error 1') < output.index('preserved'), output
        assert 'a\\000b' not in output
        flow=command('flow 1')
        assert 'stdin → "printf" → pipe [不明]' in flow and 'pipe → "cat" → >file' in flow, flow
        assert (root/'data').read_bytes()==b'a\0b'
        command('ls | wc -l')
        assert 'pipe [テキスト]' in command('flow')
        command('ls 2>&1 >out | cat')
        flow=command('flow')
        assert '2→pipe' in flow and '>file' in flow
        command('true &')
        assert '未回収' in command('timeline')
        command('wait 1')
        assert '未回収' not in command('timeline')
        assert '記録なし' in command('flow 999')
        command("alias files='ls -a'")
        command('pin listing files')
        assert 'null → "ls" → pin [テキスト]' in command('flow')
        assert 'data' in command('recall listing')
        command('pin copied cat <data')
        assert '<file → "cat" → pin' in command('flow')
        assert 'ok' in command('cmp data @file:copied && echo ok')
        command('let empty = cat | wc -c')
        captured=command('flow')
        assert 'null → "cat" → pipe' in captured and 'pipe → "wc" → capture' in captured
        job=command('cat &').split('[',1)[1].split(']',1)[0]
        assert job.isdecimal()
        assert 'null → "cat" → stdout' in command('flow')
        command('wait '+job)
        assert '未回収' not in command('timeline')
    session(home,check)
    print('PASS: timeline order, status, explicit reaping, flow, redirects and NUL bytes')


def tables(home):
    root = Path(home)
    (root / 'rows').write_text('name,note\n猫,"a,b"\n犬,"c\nd"\n')
    (root / 'objects').write_text('[{"animal":"猫","count":3}]')
    def check(fd,command,until):
        command('pin rows cat rows')
        output=command('table rows csv')
        assert '猫' in output and 'a,b' in output and 'c\\nd' in output
        assert 'JSON:' in command('table rows json')
        assert 'same' in command('cmp rows @file:rows && echo same')
        command('pin j cat objects')
        assert 'animal' in command('table j json')
        assert 'same' in command('cmp objects @file:j && echo same')
    session(home,check)
    print('PASS: JSON/CSV tables, quoted newlines, invalid format and raw reuse')


def snapshots(home):
    root=Path(home)
    state=root/'saved pins'
    (root/'binary').write_bytes(bytes(range(256)))
    def save(fd, command, until):
        command('pin blob cat binary')
        command("pin text echo 'hello 猫'")
        command("alias snap='session save'")
        assert 'usage:' in command("snap 'saved pins'")
        assert not state.exists()
        command("session save 'saved pins'")
        assert state.stat().st_mode & 0o777 == 0o600
        old=state.read_bytes()
        command('unpin text')
        assert '上書き不可' in command("session save 'saved pins'")
        assert old==state.read_bytes()
    def restore(fd,command,until):
        assert 'blob' not in command('pins')
        state.chmod(0o644)
        assert '通常ファイル' in command("session restore 'saved pins'")
        state.chmod(0o600)
        command("session restore 'saved pins'")
        assert 'hello 猫' in command('recall text')
        assert '重複' in command("session restore 'saved pins'")
        assert 'intact' in command('cmp binary @file:blob && echo intact')
    session(home,save)
    session(home,restore)
    print('PASS: explicit private session snapshot, restart, permissions, no overwrite, collision and binary reuse')


def tilde_snapshots(home):
    root = Path(home)
    house = root / 'house'
    house.mkdir()
    (root / '~').mkdir()
    def check(fd, command, until):
        command('export HOME=house')
        command('pin blob echo keep')
        for path in ('~', '~/snapshot', "~/'quoted tail'"):
            assert 'usage: session' in command('session save ' + path)
        assert not (house / 'snapshot').exists()
        assert not (house / 'quoted tail').exists()
        command('session save house/snapshot')
        command("session save 'house/quoted tail'")
        command('unpin blob')
        for path in ('~/snapshot', "~/'quoted tail'"):
            assert 'usage: session' in command('session restore ' + path)
            assert 'blob' not in command('pins')
        command('session restore house/snapshot')
        for path, name in (("'~/quoted'", 'quoted'), (r'\~/escaped', 'escaped')):
            command('session save ' + path)
            assert (root / '~' / name).is_file()
            assert not (house / name).exists()
            command('unpin blob')
            command('session restore ' + path)
            assert 'blob' in command('pins')
    session(home, check)
    print('PASS: session snapshots reject tilde expansion and keep literal tilde paths')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-results-') as home:
        timeline(home)
    with tempfile.TemporaryDirectory(prefix='rush-tables-') as home:
        tables(home)
    with tempfile.TemporaryDirectory(prefix='rush-snapshot-') as home:
        snapshots(home)
    with tempfile.TemporaryDirectory(prefix='rush-tilde-') as home:
        tilde_snapshots(home)
