"""Issue 19: use only disposable homes and fixed fixtures."""
from pathlib import Path
import os
import subprocess
import tempfile
import time
from jobs_pty import RUSH, session


def run(root, source, args=(), timeout=6):
    (root/'test.rush').write_text(source)
    return subprocess.run([RUSH,'test.rush',*args],cwd=root,env=dict(HOME=str(root),PATH='.:/usr/bin:/bin',TMPDIR=str(root)),stdin=subprocess.DEVNULL,capture_output=True,timeout=timeout)


def tool(root,name,script):
    file=root/name
    file.write_text('#!/bin/sh\n'+script+'\n')
    file.chmod(0o700)


def dispatch(root):
    tool(root,'echo','echo external >> log; echo external')
    tool(root,'producer','echo local >> log; printf "local:%s\\n" "$1"')
    source="""fn echo value {
    printf 'local:%s\\n' $value
}
echo 'two words'
let r = echo 'two words'
let t = r.text()
printf 'capture:%s' $t
"""
    out=run(root,source)
    assert out.stdout==b'local:two words\ncapture:local:two words\n',out
    # Missing and excessive arguments must be rejected before starting any
    # stage; a function name is never an invitation to run the fixture.
    for bad in ['let x = echo','let x = spawn echo','pin x echo','true | echo','let x = true | echo',"let x = 'value'\nlet z = echo $x $x | cat", "alias other echo\ntrue | other 'x'"]:
        out=run(root,'fn echo arg {\ntrue\nprintf %s $arg\n}\n'+bad)
        assert out.returncode and not (root/'log').exists(),(bad,out)
    recursive=run(root, 'fn echo {\ntrue\necho\n}\nlet r = echo\nprintf %s $r.status')
    assert recursive.stdout == b'2' and not (root/'log').exists(), recursive
    (root/'.rushrc').write_text("path prepend .\nalias echo='printf ALIAS'\n")
    def check(fd,command,until):
        os.write(fd,b'echo')
        until('echo → "printf"'.encode())
        assert 'ALIAS' in command('')
        command('fn echo value {\nproducer $value | cat\n}')
        for start in ['','let r = ']:
            os.write(fd,(start+"echo 'a b'").encode())
            until('関数 "echo"'.encode())
            if start:
                command('')
                assert 'local:a b' in command('printf %s $r.text()')
            else:
                assert 'local:a b' in command('')
        os.write(fd,b'./echo')
        until('外部パス "./echo"'.encode())
        assert 'external' in command('')
    session(str(root),check)
    assert (root/'log').read_text().splitlines()==['local','local','external']
    print('PASS function/alias/path dispatch and capture, unsupported forms do not run')


def collisions(root):
    for toolname in ['demo','try','cd','first','rm','readit','other']:
        tool(root,toolname,'echo '+toolname+' >> wrong')
    tool(root,'emit', 'echo local >> calls; printf "local:%s\\n" "$1"')
    r=run(root,"fn try x {\nemit $x\n}\ntry 'demo'\nlet r = try 'demo'\nprintf %s $r.text()")
    assert r.stdout==b'local:demo\n'*2 and (root/'calls').read_bytes()==b'local\nlocal\n',r
    for name in ['await','cancel','spawn','let','for','if','else','fn']:
        assert run(root,'fn '+name+' x {\nemit $x\n}').returncode==2
    for pipe in ['printf x | cd','first | cd | cat','cd | first']:
        r=run(root,'pin p '+pipe)
        assert r.returncode and b'pin ' in r.stderr,r
    rc=root/'.rushrc'
    rc.write_text("path prepend .\nalias readit='cat <<< @rows'\n")
    def check(fd,command,until):
        assert 'リダイレクト' in command('reload')
        assert 'リダイレクト' in command("alias other='cat <<< @rows'")
        command("let opts = (printf '%s\\n' -f).lines()")
        os.write(fd,b'rm -i ...$opts')
        until('rm: 作用・確認動作は不明'.encode())
        os.write(fd,b'\x03')
        until(b'\x1b[?2004l')
        until(b'%> ')
        assert 'alive' in command('echo alive')
    session(str(root),check)
    assert not (root/'wrong').exists()
    print('PASS try name, pin all stages, dynamic flags and alias input rejection')


def provenance(root):
    for name in ['wrong','jq','tee','consume','gzip','git','rg','grep','tail','sort','uniq','wc']:
        tool(root,name,'echo '+name+' >> launched')
    for line,values in [
        ('pin p ...$argv',['wrong']),
        ('pin ...$argv',['p','wrong']),
        ('pin p ...$argv | wrong',['wrong','arg']),
        ("alias save='pin'\nsave p ...$argv",['wrong']),
        ("alias save='pin p'\nsave ...$argv",['wrong','arg']),
        ("let wrapper = 'pin'\n$wrapper p ...$argv",['wrong']),
        ('pin p wr*',['ignored']),
        ('alias ...$argv\nrunme',['runme','wrong']),
    ]:
        r=run(root,line,values)
        assert r.returncode and not (root/'launched').exists(),(line,r)
    tool(root,'record',r'''printf '%s\0' "$@" >> received''')
    for line in ['pin p record ...$argv',"alias save='pin p record'\nsave ...$argv", "alias save='pin p'\nsave record ...$argv"]:
        r=run(root,line,['wrong','two words'])
        assert not r.returncode,r
    assert (root/'received').read_bytes()==b'wrong\0two words\0'*3
    (root/'.rushrc').write_text("path prepend .\nalias write='tee'\n")
    def check(fd,command,until):
        command("let opts = (printf '%s\\n' -a -r).lines()")
        command("let flag = ++ '--' 'append'")
        command('alias save tee $flag')
        command("alias unsure='tee --unknown'")
        command("let flag = ++ '-' 't'")
        command('alias verify gzip $flag')
        command("alias inspect='gzip --unknown'")
        command("let change = ++ '-' 'C'")
        command('alias repo git $change')
        command('alias odd git --unknown')
        command("let option = ++ '-' 'o'")
        command('alias store sort $option')
        command('alias unique uniq data')
        for alias,program,prefix,option in [('replace','rg','-','r'), ('walk','grep','-','r'), ('watch','tail','-','F'), ('follow','tail','--','follow')]:
            command(f"let flag = ++ '{prefix}' '{option}'")
            command(f'alias {alias} {program} $flag')
        command('fn sample {\nconsume <<< @rows\n}')
        for line,expected,forbidden in [
            ('tee log','表示と上書き','表示と追記'),
            ('tee -a log','表示と追記','表示と上書き'),
            ('tee --append log','表示と追記','表示と上書き'),
            ('save log','表示と追記','表示と上書き'),
            ('tee --unknown log','書き込み方法は不明','表示と上書き'),
            ('unsure log','書き込み方法は不明','表示と上書き'),
            ('tee log --append','書き込み方法は不明','表示と上書き'),
            ('tee -- --append','表示と上書き','表示と追記'),
            ('sort data | wc -l','[テキスト]','ファイルへ書き込み'),
            ('sort --reverse data | wc -l','逆順に並べ替え','書き込み指定'),
            ('sort -- --output | wc -l','[テキスト]','書き込み指定'),
            ('uniq --unique -d | wc -l','オプションの作用・出力型は不明','[テキスト]'),
            ('grep -EF x | wc -l','オプションの作用・出力型は不明','[テキスト]'),
            ('grep --ignore-case x | wc -l','大小文字無視','作用・出力型は不明'),
            ('grep --unknown x | wc -l','オプションの作用・出力型は不明','[テキスト]'),
            ('uniq data | wc -l','[テキスト]','ファイル書き込み'),
            ('sort -o out data | wc -l','ファイルへ書き込み指定','[テキスト]'),
            ('sort --output out data | wc -l','ファイルへ書き込み指定','[テキスト]'),
            ('store out data | wc -l','ファイルへ書き込み指定','[テキスト]'),
            ('uniq data out | wc -l','ファイル書き込み指定','[テキスト]'),
            ('unique out | wc -l','ファイル書き込み指定','[テキスト]'),
            ('sort ...$opts data | wc -l','出力型は不明','[テキスト]'),
            ('rg -r NEW OLD file','オプションの作用・出力型は不明','再帰'),
            ('replace NEW OLD file','オプションの作用・出力型は不明','再帰'),
            ('grep -r OLD dir','再帰','作用・出力型は不明'),
            ('walk OLD dir','再帰','作用・出力型は不明'),
            ('tail -F log','末尾を追跡・待機','末尾を読む'),
            ('watch log','末尾を追跡・待機','末尾を読む'),
            ('tail --follow log','末尾を追跡・待機','末尾を読む'),
            ('follow log','末尾を追跡・待機','末尾を読む'),
            ('tail log','末尾を読む','追跡・待機'),
            ('tail --unknown log','オプションの作用・出力型は不明','末尾を読む'),
            ('git -C status reset --hard','警告: 変更を破棄','状態・履歴・差分を表示'),
            ('repo status reset --hard','警告: 変更を破棄','状態・履歴・差分を表示'),
            ('git -C reset status','状態・履歴・差分を表示','警告: 変更を破棄'),
            ('repo reset status','状態・履歴・差分を表示','警告: 変更を破棄'),
            ('git --unknown status reset --hard','オプションの作用・出力型は不明','状態・履歴・差分を表示'),
            ('odd status reset --hard','オプションの作用・出力型は不明','状態・履歴・差分を表示'),
            ('gzip -t report.gz','整合性検査','ファイル変更'),
            ('verify report.gz','整合性検査','ファイル変更'),
            ('gzip -c report | jq .','型注意: gzip','整合性検査'),
            ('verify report.gz | jq .','整合性検査','型注意:'),
            ('gzip --unknown report.gz','オプションの作用・出力型は不明','ファイル変更'),
            ('inspect report.gz | jq .','オプションの作用・出力型は不明','型注意:'),
            ('tee ...$opts log','作用・出力型は不明','表示と上書き'),
            ('write ...$opts log','作用・出力型は不明','表示と上書き'),
            ('jq . | jq .','[JSON]','作用・出力型は不明'),
            ('jq ...$opts . | jq .','| JSON を処理','[JSON]'),
            ('jq . | jq ...$opts .','作用・出力型は不明','[JSON]'),
            ('let r = sample','stdin=不明','stdin=null'),
            ('let r = spawn sample','stdin=不明','stdin=null'),
            ('for x in stream lines sample {','stdin=不明','stdin=null'),
        ]:
            os.write(fd,b'\x1b[200~'+line.encode()+b'\x1b[201~')
            shown=until(expected.encode())
            os.write(fd,b'\x03')
            shown+=until(b'\x1b[?2004l')
            until(b'%> ')
            assert forbidden.encode() not in shown,(line,shown[-200:])
        assert 'alive' in command('echo alive')
    session(str(root),check)
    assert not (root/'launched').exists() and not (root/'log').exists()
    assert not (root/'out').exists()
    print('PASS pin target, sort/uniq file vs pipe, rg/grep/tail/git -C, aliases and unknown arguments')


def alias_values(root):
    tool(root,'record',r'''printf '%s\0' "$@" >> args''')
    for name in ['wrong','say']:
        tool(root,name,'echo '+name+' >> wrong_call')
    # NAME=... parses literal source only. A resolved value must not become
    # alias source even after forwarding through another alias or a function.
    base="let label = 'two words'\nlet spec = ++ 'say=record ' $label\n"
    for definition in [
        'alias $spec',
        "let value = 'say=wrong'\nalias $value",
        'pin text printf %s $spec\nalias @text',
        "alias make='alias'\nmake $spec",
        "alias make alias $spec\nmake",
        'fn make x {\nalias $x\n}\nmake spec',
    ]:
        r=run(root,base+definition+'\nsay')
        assert r.returncode==2 and b'alias NAME=' in r.stderr,(definition,r)
        assert not (root/'args').exists() and not (root/'wrong_call').exists()
    r=run(root,base+"let cmd = 'alias'\n$cmd $spec\nsay")
    assert r.returncode==2 and '変数や固定した値'.encode() in r.stderr,r
    assert not (root/'args').exists() and not (root/'wrong_call').exists()
    for definition in ["alias say='record \"two words\"'",'alias say record $label',
                       "alias say record 'two words'"]:
        r=run(root,base+definition+'\nsay')
        assert not r.returncode,r
    assert (root/'args').read_bytes()==b'two words\0'*3
    assert not (root/'wrong_call').exists()
    print('PASS only literal alias specs are parsed, dynamic argv stays one argument')
    if os.uname().sysname=='Linux':
        (root/'log').write_bytes(b'old\n')
        r=run(root,"let flag = ++ '--' 'append'\nalias save tee $flag\nprintf 'new\\n' | save log")
        assert r.returncode==0 and r.stdout==b'new\n' and (root/'log').read_bytes()==b'old\nnew\n',r
        print('PASS GNU tee --append through alias preserves old data')


def pending_preview(root):
    for name in ['tee','cat','jq','wrong']:
        tool(root,name,'echo '+name+' >> launched')
    (root/'.rushrc').write_text("path prepend .\nalias match='tee -a'\n")
    def check(fd,command,until):
        def preview(source,expected,excluded,ctrl_j=False):
            if ctrl_j:
                prefix,final=source.rsplit('\n',1)
                os.write(fd,(prefix+'\n').encode())
                source=final
            os.write(fd,b'\x1b[200~'+source.encode()+b'\x1b[201~')
            shown=until(expected.encode())
            os.write(fd,b'\x03')
            shown+=until(b'\x1b[?2004l')
            until(b'%> ')
            for bad in excluded:
                assert bad.encode() not in shown,(source,bad,shown[-200:])
        preview("let r = tee 'log'",'stdin=null',['stdin=不明'])
        preview('match log','表示と追記',['表示と上書き'])
        for prefix,call in [
            ('fn tee path {\ncat <<< @rows\n}',"let r = tee 'log'"),
            ("alias tee='cat'","let r = tee 'log'"),
            ("alias match='tee'",'match log'),
            ("alias jq='wrong'",'jq . | jq .'),
            ("fn jq {\nwrong\n}",'let r = spawn jq'),
        ]:
            preview(prefix+'\n'+call,'stdin=不明',['表示と上書き','表示と追記','stdin=null','[JSON]'],True)
        preview("alias tee='cat' && tee log",'先行コマンドが未確定',['表示と上書き'])
        # Cancellation must leave the original snapshot intact.
        preview('match log','表示と追記',['表示と上書き'])
        preview("let r = tee 'log'",'stdin=null',['stdin=不明'])
        assert 'alive' in command('echo alive')
    session(str(root),check)
    assert not (root/'launched').exists() and not (root/'log').exists()
    print('PASS Ctrl+J pending function/alias: no stale effect, stdin or downstream type, no launches')


def builtins(root):
    for name in ('session','exit','cd','image'):
        tool(root,name,'echo launched >> marker')
    def check(fd,command,until):
        command('alias save session save')
        command('alias quit exit')
        command('alias ext ./session')
        for source,expected,bad in [
            ('session save backup','全固定結果をファイルに保存','実行不可'),
            ("session restore 'backup'",'固定結果の復元','実行不可'),
            ("session 'save' backup",'直接指定が必要','ファイルに保存'),
            ('session save $path','直接指定が必要','ファイルに保存'),
            ('save backup','直接指定が必要','ファイルに保存'),
            ('let r = session save backup','組み込みは捕捉不可','ファイルに保存'),
            ('session save backup | cat','組み込みは単独','ファイルに保存'),
            ('exit','シェルを終了','実行不可'),
            ('quit','シェルを終了','実行不可'),
            ('let r = exit','組み込みは捕捉不可','シェルを終了'),
            ('let r = spawn quit','組み込みは捕捉不可','シェルを終了'),
            ('pin p exit','組み込みは捕捉不可','シェルを終了'),
            ('echo hello | exit','組み込みは単独','シェルを終了'),
            ('exit > backup','組み込みは単独','シェルを終了'),
            ('let r = ./exit','外部パス','シェルを終了'),
            ('./session save backup','外部パス','ファイルに保存'),
            ('ext save backup','外部パス','ファイルに保存'),
            ('for row in stream lines cd dir {','組み込みは捕捉不可','ディレクトリ変更'),
        ]:
            os.write(fd,b'\x1b[200~'+source.encode()+b'\x1b[201~')
            shown=until(expected.encode())
            os.write(fd,b'\x03')
            shown+=until(b'\x1b[?2004l')
            until(b'%> ')
            assert bad.encode() not in shown,(source,shown[-150:])
        assert 'alive' in command('echo alive')
    session(str(root),check)
    assert not (root/'marker').exists() and not (root/'backup').exists()
    print('PASS 18 builtin eligibility previews: direct, alias, capture, pipe and path')


def job_preview(root):
    tool(root,'echo','echo wrong >> launched')
    tool(root,'sender','echo $$ > pending; exec sleep 25')
    (root/'.rushrc').write_text('path prepend .\n')
    def check(fd,command,until):
        command('let job = spawn ./sender')
        deadline=time.monotonic()+2
        while not (root/'pending').exists() or not (root/'pending').read_text().strip():
            assert time.monotonic()<deadline
            time.sleep(.005)
        for aliased in (False,True):
            for verb,description in [('cancel','ジョブを中断・回収'),('await','ジョブの終了を待機')]:
                if aliased:
                    command('alias '+verb+' echo')
                line='pin p '+verb+' job'
                os.write(fd,b'\x1b[200~'+line.encode()+b'\x1b[201~')
                shown=until('pin: 言語操作は実行不可'.encode())
                os.write(fd,b'\x03')
                shown+=until(b'\x1b[?2004l')
                until(b'%> ')
                assert b'echo' not in shown and '引数を出力'.encode() not in shown,line
                assert 'この位置で' in command(line)
                os.kill(int((root/'pending').read_text()),0)
                for prefix in ('','try: ','let result = ','if '):
                    line=prefix+verb+' job'+(' {' if prefix=='if ' else '')
                    os.write(fd,b'\x1b[200~'+line.encode()+b'\x1b[201~')
                    shown=until(description.encode())
                    os.write(fd,b'\x03')
                    shown+=until(b'\x1b[?2004l')
                    until(b'%> ')
                    assert b'echo' not in shown and '引数を出力'.encode() not in shown,line
                    os.kill(int((root/'pending').read_text()),0)
        command('cancel job')
        try:
            os.kill(int((root/'pending').read_text()),0)
        except ProcessLookupError:
            pass
        else:
            raise AssertionError('actual cancel did not cancel job')
        command('let job = spawn printf received')
        command('let result = await job')
        assert 'received' in command('printf %s $result.text()')
    session(str(root),check)
    assert not (root/'launched').exists()
    print('PASS 16 job previews + 4 pin preview/refusal pairs with and without aliases, actual cancel and await')


def trailing(root):
    tool(root,'record',r'''printf '%s\0' "$@"; exit 37''')
    unicode_cases=[(text,text.encode()) for text in ['end\u3000','\u3000','\u3000file\u3000','end\u00a0','end\u2003\u3000','two\u3000words']]
    for raw,expected in unicode_cases+[('end\\ ',b'end '),('tab\\\t',b'tab\t'),('\\ ',b' '),('end\\  ',b'end '),('end\\\\ ',b'end\\'),("'a b '",b'a b ')]:
        line='record fixed '+raw
        for prefix in ['', 'try: ', '  try:   ']:
            r=run(root,prefix+line+'\n')
            assert r.returncode==37 and r.stdout==b'fixed\0'+expected+b'\0',(line,prefix,r)
        r=run(root,'let r = '+line+'\ncat <<< $r.stdout')
        assert r.stdout==b'fixed\0'+expected+b'\0',(raw,r)
    print('PASS 12 trailing/Unicode separators: direct, try:, indented try: and captured byte identity')


def byte_input(root):
    data=bytes(range(256))*4096+b'\n'
    (root/'data').write_bytes(data)
    tool(root,'get',"echo once >> count; printf 'err\\000\\377\\n' >&2; exec /bin/cat data")
    source='''let r = get
cat <<< $r.stdout > one
let t = cat <<< $r.stdout | cat
pin-from saved t.stdout
cat <<< @saved > two
cat <<< $r.stderr > err
let blank = true
cat <<< $blank.stdout > empty
head -c 1 <<< $r.stdout
'''
    result=run(root,source)
    assert result.returncode==0 and result.stdout.endswith(b'\0'),result
    assert (root/'empty').read_bytes()==b''
    assert (root/'one').read_bytes()==(root/'two').read_bytes()==data
    assert (root/'err').read_bytes()==b'err\0\xff\n' and (root/'count').read_text()=='once\n'
    for bad in ['get < data <<< @saved','get <<< @saved < data','get | cat <<< @saved','get <<< @saved <<< @saved','get <<< @file:saved']:
        assert run(root,bad).returncode and (root/'count').read_text()=='once\n'
    # At the capture limit the feeder must deliver every byte, including the tail.
    limit_data=bytes(range(256))*32768
    (root/'limit').write_bytes(limit_data)
    r=run(root,'let r = cat limit\ncat <<< $r.stdout')
    assert r.returncode==0 and r.stdout==limit_data,(r.returncode,len(r.stdout),r.stderr)
    tool(root,'hold','echo $$ > pid; echo WAITING; exec sleep 10')
    def check(fd,command,until):
        command('let r = cat data')
        os.write(fd,b'./hold <<< $r.stdout\r')
        until(b'WAITING')
        os.write(fd,b'\x03')
        until(b'%> ')
        assert 'alive' in command('echo alive')
        try:
            os.kill(int((root/'pid').read_text()),0)
        except ProcessLookupError:
            pass
        else:
            raise AssertionError('reader not reaped')
    session(str(root),check)
    # A leaked pipe per early exit would exhaust this process's descriptor limit.
    import resource
    def limit():
        resource.setrlimit(resource.RLIMIT_NOFILE,(48,48))
    (root/'many').write_text('let r = cat data\n'+('head -c 1 <<< $r.stdout\n'*64))
    p=subprocess.run([RUSH,'many'],cwd=root,env=dict(HOME=str(root),PATH='/usr/bin:/bin'),preexec_fn=limit,capture_output=True,timeout=12)
    assert p.stdout==b'\0'*64 and p.returncode==0,p
    print('PASS byte input: reuse, size, empty, conflicts, Ctrl-C, child and FD cleanup')


def handoff(root):
    import sys
    data=bytes(range(256))*4096+b'\n'
    (root/'data').write_bytes(data)
    helper=root/'handoff'
    helper.write_text('#!'+sys.executable+'\n'+'''import os, sys, time, signal
from pathlib import Path
parent=os.getpid()
if os.fork(): os._exit(0)
signal.signal(signal.SIGINT, signal.SIG_IGN if len(sys.argv)>2 else signal.SIG_DFL)
for _ in range(200):
    if os.getppid()!=parent: break
    time.sleep(.005)
time.sleep(.1)
if sys.argv[1] in ['wait','input','output','error']:
    if sys.argv[1]=='input':
        os.close(1)
        os.close(2)
    elif sys.argv[1]=='output':
        os.close(0)
        os.close(2)
    elif sys.argv[1]=='error':
        os.close(0)
        os.close(1)
    Path('group').write_text(f'{parent} {os.getpid()} {os.getpgrp()}')
    with open('/dev/tty','wb') as tty: tty.write(b'HANDOFF\\\\n')
    time.sleep(9)
else:
    sys.stdout.buffer.write(sys.stdin.buffer.read(1 if sys.argv[1]=='early' else -1))
''')
    helper.chmod(0o700)
    prefix='let r = cat data\n'
    for mode,expected in [('full',data),('early',data[:1])]:
        source=prefix+'let copy = ./handoff '+mode+' <<< $r.stdout\ncat <<< $copy.stdout'
        r=run(root,source)
        assert r.returncode==0 and r.stdout==expected,(mode,r.returncode,len(r.stdout),r.stderr[:100])
    def gone(pid):
        deadline=time.monotonic()+2
        while time.monotonic()<deadline:
            try:
                os.kill(pid,0)
            except ProcessLookupError:
                return
            time.sleep(.01)
        raise AssertionError(('handoff still alive',pid))
    def check(fd,command,until):
        command('let r = cat data')
        for mode,count in [('full',len(data)),('early',1)]:
            command('let copy = ./handoff '+mode+' <<< $r.stdout')
            assert command('wc -c <<< $copy.stdout').strip().split()[0]==str(count)
            command('cat <<< $copy.stdout > received')
            assert (root/'received').read_bytes()==data[:count]
        tool(root,'ignore',"trap '' INT; echo $$ > ignoring; echo IGNORED >&2; exec sleep 9")
        tool(root,'produce','echo $$ > producer_pid; echo line; exec sleep 12')
        for body in ['./ignore','./ignore | cat','try: ./ignore']:
            os.write(fd,('for x in stream lines ./produce {\n'+body+'\n}\r').encode())
            until(b'IGNORED\r\n')
            child=int((root/'ignoring').read_text())
            producer=int((root/'producer_pid').read_text())
            os.kill(child,0)
            os.kill(producer,0)
            os.write(fd,b'\x03')
            until(b'%> ')
            gone(child)
            gone(producer)
            assert 'alive' in command('echo alive')
        for mode in ['output','error']:
            command('fn hold_'+mode+' {\n./handoff '+mode+'\n}')
        from itertools import product
        sources=['./handoff wait <<< $r.stdout','./handoff input <<< $r.stdout','hold_output','hold_error']
        command('fn ignore_int {\n./handoff output ignore\n}')
        checks=list(product(['capture','cancel'],sources))
        checks.extend(('capture',src) for src in ['ignore_int','./handoff error ignore','./handoff input ignore <<< $r.stdout'])
        checks.append(('await','ignore_int'))
        # EOF on stream stdout must not release the group if stdin is blocked.
        checks.append(('stream','./handoff input <<< $r.stdout'))
        checks.append(('direct','./handoff input ignore <<< $r.stdout'))
        for source in ['./handoff input ignore <<< $r.stdout','./handoff input ignore <<< $r.stdout | cat','let nested = ./handoff output ignore','let nested = ignore_int','pin rows ./handoff output ignore','let task = spawn ignore_int\nlet nested = await task']:
            checks.append(('body',source))
        for action,source in checks:
            if action in ('cancel','await'):
                command('let job = spawn '+source)
            elif action=='body':
                os.write(fd,('for x in stream lines ./produce {\n'+source+'\n}\r').encode())
            elif action=='direct':
                command(source,False)
            elif action=='stream':
                os.write(fd,('for x in stream lines '+source+' {\nlet y = $x\n}\r').encode())
            else:
                os.write(fd,('let r = '+source+'\r').encode())
            until(b'HANDOFF')
            direct,descendant,group=map(int,(root/'group').read_text().split())
            gone(direct)
            os.kill(descendant,0)
            if action=='cancel':
                command('cancel job')
            else:
                if action=='await':
                    command('let r = await job',False)
                    deadline=time.monotonic()+2
                    while os.tcgetpgrp(fd)!=group:
                        assert time.monotonic()<deadline
                        time.sleep(.005)
                os.write(fd,b'\x03')
                until(b'%> ')
            gone(descendant)
            gone(group)
            if action=='body':
                gone(int((root/'producer_pid').read_text()))
            assert command('wc -c <<< $r.stdout').strip().split()[0]==str(len(data))
    session(str(root),check)
    print('PASS inherited pipes: delayed 1048577 B, early 1 B, Ctrl-C and cancel × all/stdin/stdout/stderr + stream stdin + SIG_IGN capture and await + 6 piped and 3 ordinary stream bodies')


def spread(root):
    tool(root,'args',r'''echo once >> count
printf '%s\0' "$@"''')
    items=['two words','','\n','-x','*','@bad','>','...$argv','猫']
    raw=b''.join(s.encode()+b'\0' for s in items)
    (root/'names').write_bytes(raw)
    for name in ['argv','files']:
        out=run(root,"let files = (cat names).paths0()\nargs before ...$"+name+" after",items)
        assert out.stdout==b'before\0'+raw+b'after\0',out
    for source in ['args ...$argv',"let a = (printf '[{}]').json()\nargs ...$a","let s = 'text'\nargs ...$s",'args > ...$argv']:
        out=run(root,source)
        assert out.returncode and not out.stdout,(source,out.returncode)
    (root/'big').write_bytes(b'x'*4000000)
    out=run(root,'let a = (cat big).lines()\nargs ...$a')
    assert out.returncode and b'os error 7' in out.stderr,out.stderr[:100]
    assert (root/'count').read_bytes()==b'once\nonce\n'
    out=run(root,"printf %s '...$argv'")
    assert out.stdout==b'...$argv'
    print('PASS spread: argv and paths, boundary, empty, types and OS limit')


def compose(root):
    text='  a | b > x * @y\n'
    (root/'data').write_text(text)
    source=r'''let value = (cat data).text()
let option = ++ '--name=' $value
let path = ++ 'dir ' $value '.out'
printf '%s\0' $option pre$value "$value" > $path
'''
    out=run(root,source)
    assert out.returncode==0,out
    assert (root/('dir '+text+'.out')).read_bytes()==('--name='+text+'\0pre$value\0$value\0').encode()
    assert not (root/'x').exists()
    for bad in ['++','++ missing',"++ 'prefix' $argv","++ 'unclosed",'++ $missing',r"++ $r.text()"]:
        out=run(root,r"let r = printf 'a\000b'"+'\nlet x = '+bad+'\ntouch marker')
        assert out.returncode and not (root/'marker').exists(),bad
    print('PASS explicit scalar concatenation: path and option bytes, no reparse')


def failure(root):
    tool(root,'diagnose',r'''printf 'private stdout'; printf 'DIAG_37\000\377' >&2; exit "$1"''')
    for code,wait,show in [(37,'try: await job',True),(37,'await job',False),(0,'try: await job',False)]:
        r=run(root,f'let job = spawn diagnose {code}\n{wait}')
        assert r.returncode==code and not r.stdout,(code,wait,r)
        assert r.stderr.count(b'DIAG_37\0\xff')==int(show),(code,wait,r)
    r=run(root,"fn wrap job {\ntry: await job\ntouch missed\n}\nlet job = spawn diagnose 37\nwrap job\ntouch missed")
    assert r.returncode==37 and r.stderr.startswith(b'DIAG_37\0\xff\n') and b'try:' in r.stderr and not (root/'missed').exists(),r
    for body,code,expected in [
        ('await job',37,1),('try: await job',37,1),
        ('if true {\nawait job\n}',37,1),
        ('for x in argv {\nawait job\n}',37,1),
        ('await job\ntrue',0,0),('await job\nfalse',1,0),
        ('if await job {\nfalse\n} else {\ntrue\n}',0,0),
    ]:
        source='fn wrap job {\n'+body+'\n}\nfn outer job {\nwrap job\n}\nlet job = spawn diagnose 37\n'
        for call in ['try: wrap job','try: outer job','try: true && wrap job',
                     'try: false || outer job','try: wrap job && true']:
            r=run(root,source+call,['once'])
            assert r.returncode==code and not r.stdout and r.stderr.count(b'DIAG_37\0\xff')==expected,(body,call,r)
            assert r.stderr.count(b'try:')==int(code!=0),(body,call,r.stderr)
    definition="fn stop {\ntry: sh -c 'exit 37'\ntouch missed\n}\n"
    for action in ['stop','if stop {\ntrue\n} else {\ntouch missed\n}', 'for x in argv {\nstop\ntouch missed\n}', "try: sh -c 'exit 37'"]:
        r=run(root,definition+action+'\ntouch missed',['a','b'])
        assert r.returncode==37 and b'try:' in r.stderr and not (root/'missed').exists(),r
    r=run(root,"let x = (printf bad).json()\ntouch missed")
    assert r.returncode==2 and b'JSON' in r.stderr and b'try:' not in r.stderr and not (root/'missed').exists(),r
    r=run(root,'try: false || true\ntry: yes | head -n 1\nfalse && touch missed\necho ok')
    assert r.stdout==b'y\nok\n' and not (root/'missed').exists(),r
    def check(fd,command,until):
        assert 'try:' in command('try: false\n./missing')
        assert 'next' in command('echo next')
    session(str(root),check)
    print('PASS try: await raw diagnostic + exit 37, standalone and gated wrappers, conversion errors and REPL recovery')


def descriptor_count(pid):
    """Inspect only our live rush process, not an exec'ed child with CLOEXEC fds closed."""
    import sys
    if sys.platform != 'darwin':
        return len(os.listdir(f'/proc/{pid}/fd'))
    # PROC_PIDLISTFDS returns one proc_fdinfo (int32 fd, uint32 type) per fd.
    # Allocate more than the test process's 32-fd limit and reject truncation.
    import ctypes
    entries=ctypes.create_string_buffer(64*8)
    proc=ctypes.CDLL('/usr/lib/libproc.dylib',use_errno=True)
    size=proc.proc_pidinfo(pid,1,0,entries,len(entries))
    assert 24<=size<len(entries) and size%8==0,(size,ctypes.get_errno())
    return size//8


def stream(root):
    # Without early delivery the producer times out before emitting the second row.
    tool(root,'handshake',r'''printf 'first\n'
i=0
while [ ! -f ack ]; do
    sleep 0.01
    i=$((i+1))
    if [ $i -gt 200 ]; then exit 18; fi
done
printf 'second\r\nlast' ''')
    r=run(root,"for x in stream lines handshake {\n    echo $x\n    touch ack\n}")
    assert r.stdout==b'first\nsecond\nlast\n' and r.returncode==0,r
    data=(b'a'*8191+'猫'.encode()+b' b\n-x\0')*2
    (root/'items').write_bytes(data)
    r=run(root,r'''for x in stream paths0 cat items | cat {
    printf '%s\0' $x
}''')
    assert r.returncode==0 and r.stdout==data,r.stderr
    r=run(root,"for x in stream lines sh -c 'echo first; exit 23' {\necho $x\n}\ntouch missed")
    assert r.returncode==23 and r.stdout==b'first\n' and not (root/'missed').exists(),r
    for data,expected in [(b'a'*1048577,b'MiB'),(b'\xff',b'UTF-8')]:
        (root/'items').write_bytes(data)
        r=run(root,'for x in stream lines cat items {\ntouch missed\n}')
        assert r.returncode==2 and expected in r.stderr and not (root/'missed').exists(),r
    # CR counts towards the limit even though CRLF is stripped. Avoid passing
    # the large string in argv, where the OS has a separate, smaller limit.
    for size,code in [(1048575,0),(1048576,2)]:
        (root/'items').write_bytes(b'x'*size+b'\r\n')
        r=run(root,'for x in stream lines cat items {\necho ok\n}')
        assert r.returncode==code and r.stdout==(b'' if code else b'ok\n'),r
    # Compare the interpreter process alone across 16x input sizes.
    import sys
    script=root/'test.rush'
    script.write_text('for x in stream lines cat items {\nlet copy = $x\n}\n')
    peaks=[]
    for mib in [1,16]:
        with (root/'items').open('wb') as f:
            for _ in range(mib*16):
                f.write(b'x'*65535+b'\n')
        p=subprocess.Popen([RUSH,script],cwd=root,env=dict(HOME=str(root),PATH='/usr/bin:/bin'))
        _,status,usage=os.wait4(p.pid,0)
        p.returncode=os.waitstatus_to_exitcode(status)
        assert p.returncode==0
        peaks.append(round(usage.ru_maxrss/(1024 if sys.platform=='darwin' else 1)))
    print('stream peak KiB (1/16 MiB):',peaks)
    assert peaks[1]-peaks[0]<8192,peaks
    tool(root,'block','echo $$ > stream_pid; echo ready; exec sleep 10')
    def reaped(marker='stream_pid'):
        try:
            os.kill(int((root/marker).read_text()),0)
        except ProcessLookupError:
            return
        raise AssertionError(('not reaped',marker))
    # One stopped stage is enough to block the other stage and the feeder.
    # Neither a producer nor a synchronous body can be resumed with fg.
    tool(root,'feed','echo $$ > feeder; exec cat')
    tool(root,'stopper','head -c 1 > /dev/null; echo $$ > stopped; kill -STOP $$')
    pipeline='feed <<< $r.stdout | stopper'
    (root/'items').write_bytes(b'x'*1048576)
    for producer,body,code in [(pipeline,'true',2),('block','try: '+pipeline,1)]:
        r=run(root,'let r = cat items\nfor x in stream lines '+producer+' {\n'+body+'\n}\ntouch missed')
        assert r.returncode==code and '停止'.encode() in r.stderr and not (root/'missed').exists(),r
        reaped('feeder')
        reaped('stopped')
        if producer=='block': reaped()
    r=run(root,'for x in stream lines block {\ntry: false\n}\ntouch missed')
    assert r.returncode==1 and not (root/'missed').exists(),r
    reaped()
    def check(fd,command,until):
        tool(root,'quiet','echo $$ > stream_pid; echo WAITING >&2; exec sleep 10')
        os.write(fd,b'for x in stream lines ./quiet {\nlet copy = $x\n}\r')
        until(b'WAITING\r\n')
        os.write(fd,b'\x03')
        until(b'%> ')
        reaped()
        assert 'alive' in command('echo alive')

        # No sleep or synchronization gap after the body prints: a terminal
        # handoff to a dying echo used to swallow this interrupt.
        for _ in range(5):
            os.write(fd,b'for x in stream lines ./block {\necho $x\n}\r')
            until(b'ready\r\n')
            os.write(fd,b'\x03')
            until(b'%> ')
            reaped()
        assert 'alive' in command('echo alive')

        def gone(pid):
            deadline=time.monotonic()+2
            while time.monotonic()<deadline:
                try:
                    os.kill(pid,0)
                except ProcessLookupError:
                    return
                time.sleep(.01)
            raise AssertionError(('still present',pid))

        # Only the grandchild holds stdout. Prove the direct stage has already
        # been reaped before sending the interrupt.
        tool(root,'orphan','echo $$ > stream_pid; sleep 8 & echo $! > descendant; echo ORPHAN >&2')
        os.write(fd,b'for x in stream lines ./orphan {\necho $x\n}\r')
        until(b'ORPHAN\r\n')
        gone(int((root/'stream_pid').read_text()))
        descendant=int((root/'descendant').read_text())
        leader=os.getpgid(descendant)
        os.write(fd,b'\x03')
        until(b'%> ')
        gone(descendant)
        gone(leader)
        assert 'alive' in command('echo alive')
    session(str(root),check)

    # Keep the same interpreter alive across failures: each iteration must
    # release the stream pipe, group lease and blocked byte-input writer.
    import resource
    def failures(fd,command,until):
        command('let r = cat items')
        command("/bin/sh -c 'echo $PPID > shell_pid'")
        shell_pid=int((root/'shell_pid').read_text())
        initial=descriptor_count(shell_pid)
        tool(root,'hold_input','echo $$ > stream_pid; echo HOLDING >&2; exec sleep 10')
        for name,line in [('byte input','./hold_input <<< $r.stdout'),
                          ('stream','for x in stream lines ./hold_input <<< $r.stdout {\ntouch missed\n}')]:
            counts=[]
            for _ in range(32):
                os.write(fd,(line+'\r').encode())
                until(b'HOLDING\r\n')
                os.write(fd,b'\x03')
                until(b'%> ')
                reaped()
                counts.append(descriptor_count(shell_pid))
            assert counts==[initial]*32,(name,initial,counts)
            assert command('wc -c <<< $r.stdout').strip().split()[0]=='1048576'
            print(f'PASS same shell {shell_pid} {name}: Ctrl+C x32; child gone; fds {initial} -> {min(counts)}..{max(counts)}; 1 MiB reused')
        tool(root,'invalid',r"echo $$ > stream_pid; printf '\377\n'; exec sleep 10")
        for _ in range(32):
            output=command('for x in stream lines ./invalid <<< $r.stdout {\ntouch missed\n}')
            assert 'UTF-8' in output,output
            reaped()
        assert descriptor_count(shell_pid)==initial
        assert not (root/'missed').exists()
        assert command('wc -c <<< $r.stdout').strip().split()[0]=='1048576'
    limits=resource.getrlimit(resource.RLIMIT_NOFILE)
    try:
        resource.setrlimit(resource.RLIMIT_NOFILE,(32,limits[1]))
        session(str(root),failures)
    finally:
        resource.setrlimit(resource.RLIMIT_NOFILE,limits)
    print('PASS stream handshake, limits, partial stops, FD cleanup, producer errors, immediate Ctrl-C x5 and inherited stdout')


def workflow(root):
    names=['a b','c','d','e']
    for name in names:
        (root/name).write_bytes(b'b\na\na\n')
    tool(root,'cat',r'''printf '%s\0' "$@" >> args
exec /bin/cat "$@"''')
    (root/'.rushrc').write_text('path prepend .\n')
    pipeline='cat ...$files | sort'
    definition='fn gather files {\n    '+pipeline+'\n}'
    consumers='uniq <<< $r.stdout\nwc -l <<< $r.stdout'
    (root/'list').write_bytes(b'a b\0c\0d\0e\0')
    def check(fd,command,until):
        command('let files = (./cat_list).paths0()')
        direct=command(pipeline).replace('\r','')
        assert direct.startswith('a\n'*8+'b\n'*4),direct
        command(definition)
        command('let r = gather files')
        assert command('uniq <<< $r.stdout').replace('\r','').startswith('a\nb\n')
        assert command('wc -l <<< $r.stdout').strip().split()[0]=='12'
        os.write(fd,b'for row in stream lines rm -rf tmp {')
        until('再帰削除'.encode())
        until('1項目1 MiB'.encode())
        os.write(fd,b'\x03')
        until(b'\x1b[?2004l')
        until(b'%> ')
    tool(root,'cat_list','exec /bin/cat list')
    session(str(root),check)
    result=run(root,definition+'\nlet r = gather argv\n'+consumers,names)
    assert result.returncode==0 and result.stdout.split()==[b'a',b'b',b'12'],result
    assert (root/'args').read_bytes()==(root/'list').read_bytes()*3
    print('PASS direct → captured function → argv script, same pipeline and argument bytes')


if __name__=='__main__':
    for test in [dispatch,collisions,provenance,alias_values,pending_preview,builtins,job_preview,trailing,byte_input,handoff,spread,compose,failure,stream,workflow]:
        with tempfile.TemporaryDirectory(prefix='rush-composition-') as home:
            test(Path(home))
