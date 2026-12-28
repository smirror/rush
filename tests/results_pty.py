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
    session(home,check)
    print('PASS: timeline order, status, explicit reaping, flow, redirects and NUL bytes')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-results-') as home:
        timeline(home)
