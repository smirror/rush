"""Cross-check target selection, launch eligibility and warnings on real PTYs."""
import os
from pathlib import Path
import tempfile
from composition_pty import tool
from jobs_pty import session


def audit(root):
    # All potential external names are local probes. Git cases are *only*
    # edited, never submitted; no repository is required or inspected.
    (root/'.rushrc').write_text('path prepend .\n')
    existing = root/'existing'
    existing.write_bytes(b'before')
    marker = root/'launched'
    for name in ('jobs', 'cat', 'probe', 'git', 'pin', 'rm'):
        tool(root, name, 'echo hit >> launched; printf value; printf diag >&2')

    def check(fd, command, until):
        for line in ('alias stage ./jobs', 'alias fixed pin p cat', 'alias save pin',
                     'alias empty pin p', 'alias repo ./git', 'alias danger ./git reset'):
            command(line)
        assert not marker.exists()

        def snapshot():
            return (existing.read_bytes(), marker.read_bytes() if marker.exists() else b'')

        def preview(line, required, excluded=()):
            before = snapshot()
            os.write(fd, b'\x1b[200~'+line.encode()+b'\x1b[201~')
            until('[未実行] '.encode())
            text = until(b'\x1b[').decode()
            assert all(word in text for word in required), (line, text, required)
            assert all(word not in text for word in excluded), (line, text, excluded)
            assert snapshot() == before, line

        def discard():
            os.write(fd, b'\x03')
            until(b'\x1b[?2004l')
            until(b'%> ')

        for line, target, warning, expected in [
            ('./jobs > existing', '> "existing"（上書き）', True, b'value'),
            ('stage >> existing', '>> "existing"（追記）', False, b'valuevalue'),
            ('let r = stage 2> existing', '2> "existing"（上書き）', True, b'diag'),
            ('./jobs > existing | wc -l', '> "existing"（上書き）', True, b'value'),
            ('./probe > existing', '> "existing"（上書き）', True, b'value'),
        ]:
            overwrite = ['警告: 上書き']
            before = snapshot()[1]
            preview(line, [target]+(overwrite if warning else []), ['[テキスト]']+([] if warning else overwrite))
            command('')
            assert snapshot() == (expected, before+b'hit\n'), (line, snapshot())

        # A bad head or trailing & invalidates the *entire* pin pipeline.
        for line in ['pin', 'pin p', 'empty', 'save p', "pin p ''", 'pin p cat &',
                     'fixed &', 'save p cat &', 'fixed | cat &', 'pin p cat | cat &',
                     'pin p cat > existing &', 'pin p | cat']:
            before = snapshot()
            preview(line, ['実行不可', 'usage: pin'], ['結果を固定'])
            actual = command('')
            assert 'usage: pin' in actual and snapshot() == before, (line, actual)
        for line in ['pin bad.name cat', 'save bad.name cat']:
            before = snapshot()
            preview(line, ['実行不可', '名前は英数字'], ['結果を固定'])
            assert '名前は英数字' in command('') and snapshot() == before, line
        for line in ['pin p cat', 'fixed', 'save p cat']:
            before = snapshot()[1]
            preview(line, ['結果を固定'], ['実行不可'])
            command('')
            assert snapshot()[1] == before + b'hit\n'
            assert 'value' in command('recall p')

        known = ['git reset --hard', 'repo reset -q --hard HEAD', 'danger --hard',
                 './git -C here reset --hard HEAD --']
        unknown = ['git reset --unknown --hard', 'git reset --hard --unknown',
                   'git reset --soft --hard', 'git reset --hard --keep',
                   'repo reset --merge --hard', 'danger --hard --mixed',
                   './git reset --hard -- path', 'git --no-pager -p reset --hard',
                   'git -X reset --hard', 'git reset --patch --hard']
        for line in known + unknown:
            for pipe in ['', ' | wc -l']:
                expected = '警告: 変更を破棄' if line in known else 'オプションの作用・出力型は不明'
                excluded = '作用・出力型は不明' if line in known else '変更を破棄'
                preview(line+pipe, [expected], [excluded, '[テキスト]'])
                discard()
        for line in ['git reset -- --hard', 'git -C reset status', 'git reset --soft HEAD']:
            preview(line, ['Git'], ['変更を破棄'])
            discard()
        preview('git reset --unknown --hard > existing', ['警告: 上書き', '作用・出力型は不明'], ['変更を破棄'])
        discard()
        assert snapshot() == (b'value', b'hit\n'*8)

    session(str(root), check)
    print('PASS 5 external redirects, 14 pin refusals + 3 valid, 32 Git hints including pipes; no pre-submit effects')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-preview-') as home:
        audit(Path(home))
    assert not Path(home).exists()
