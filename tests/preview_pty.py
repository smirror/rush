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

        # Unknown options may consume the next word, or cause early exit.
        # A warning about a flag isn't a claim that any file will be removed.
        command('alias clean ./rm -r')
        victim = root/'victim'
        victim.write_bytes(b'keep')
        for line, flag in [
            ('rm -r --unknown victim', '再帰指定あり'),
            ('rm -r --help victim', '再帰指定あり'),
            ('./rm --unknown -r victim', '再帰指定あり'),
            ('clean --version victim', '再帰指定あり'),
            ('let r = clean --help victim', '再帰指定あり'),
            ('pin p clean --unknown victim', '再帰指定あり'),
            ('rm -f --unknown victim', '強制指定あり'),
            ('rm --force --help victim', '強制指定あり'),
            ('rm -r $flags victim', '再帰指定あり'),
        ]:
            for tail in ['', ' | wc -l']:
                preview(line+tail, [flag, '作用・確認動作は不明'], ['削除', '対象:', '[テキスト]'])
                discard()
        for line, label in [('clean -i -f victim', '確認なし指定'), ('rm -rf -i victim', '確認指定'),
                            ('rm -r -- --unknown', '対象:'), ('rm --recursive -- --help', '対象:')]:
            preview(line, ['警告: 再帰削除', label], ['作用・確認動作は不明'])
            discard()
        assert victim.read_bytes() == b'keep' and snapshot()[1] == b'hit\n'*8
        print('PASS 18 uncertain rm hints + 4 known, no launch or victim change')

        # A valid reload would discard these in-session settings. Probe both
        # an actual environment value and the editor's suggestion behavior.
        command('export RUSH_STATE preserved')
        (root/'.rushrc').write_text('path prepend .\nexport RUSH_STATE reset\n')
        command('suggest on')
        cases = [
            ('exit invalid', 'usage: exit', 'シェルを終了'),
            ('exit 2147483648', 'usage: exit', 'シェルを終了'),
            ('reload extra', 'usage: reload', '置き換え'),
            ('suggest invalid', 'usage: suggest', '設定を変更'),
            ('suggest off more', 'usage: suggest', '設定を変更'),
            ('highlight maybe', 'usage: highlight', '設定を変更'),
            ('gitprompt invalid', 'usage: gitprompt', '設定を変更'),
            ('prompt bad', 'usage: prompt', '設定を変更'),
            ('path prepend a:b', '空または', '設定を変更'),
            ('export missing', 'usage: export', '設定を変更'),
            ('unset RUSH_STATE extra', 'usage: unset', '設定を変更'),
            ('dirs extra', 'usage: dirs', '移動履歴を表示'),
            ('jump', 'usage: dirs', 'ディレクトリ変更'),
            ('fg x', 'usage: fg', 'ジョブを再開'),
            ('wait x', 'usage: wait', 'ジョブを待機'),
            ('flow invalid', 'usage: flow', '実行記録を表示'),
            ('pins extra', 'usage: pins', '固定結果を表示'),
            ('unpin p extra', 'usage: unpin', '固定を解除'),
            ('compare p', 'usage: compare', '固定結果を表示'),
            ('pin-from p', 'usage: pin-from', 'バイト列を固定'),
        ]
        for i, (line, message, effect) in enumerate(cases):
            # Keep the sample inside the editor's 100-entry lookback.
            command('echo history-diagnostic-token')
            alias = 'bad'+str(i)
            command('alias '+alias+' '+line)
            for spelling in [line, alias]:
                preview(spelling, ['実行不可', message], [effect])
                result = command('')
                assert message in result, (spelling, result)
                assert 'preserved' in command('printenv RUSH_STATE')
                os.write(fd, b'\x1b[200~echo history-diagnostic-\x1b[201~')
                until('token  [履歴 →]'.encode())
                discard()
        assert 'value' in command('recall p')
        for line, effect in [('exit 7', 'シェルを終了'), ('reload', '置き換え'),
                             ('suggest off', '設定を変更'), ('suggest $mode', '作用・出力型は不明')]:
            preview(line, [effect], ['実行不可'])
            discard()
        preview('suggest off', ['設定を変更'])
        command('')
        os.write(fd, b'echo history-diagnostic-\x1b[C\r')
        assert '履歴 →'.encode() not in until(b'\x1b[?2004l')
        assert b'history-diagnostic-\r\n' in until(b'%> ')
        preview('reload', ['置き換え'])
        command('')
        assert 'reset' in command('printenv RUSH_STATE')
        assert snapshot() == (b'value', b'hit\n'*8)
        print('PASS 20 builtin refusals x direct/alias, environment, pin and history preserved; valid suggest and reload take effect')

    session(str(root), check)
    print('PASS 5 external redirects, 14 pin refusals + 3 valid, 32 Git hints including pipes; no pre-submit effects')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='rush-preview-') as home:
        audit(Path(home))
    assert not Path(home).exists()
