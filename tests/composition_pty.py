"""Issue 19: use only disposable homes and fixed fixtures."""
from pathlib import Path
import os
import subprocess
import tempfile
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
    for bad in ['let x = echo','let x = spawn echo','pin x echo','true | echo','let x = true | echo',"let x = 'value'\nlet z = echo $x | cat"]:
        out=run(root,'fn echo {\ntrue\necho\n}\n'+bad)
        assert out.returncode and not (root/'log').exists(),(bad,out)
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
cat <<< $blank.stdout
head -c 1 <<< $r.stdout
'''
    result=run(root,source)
    assert result.returncode==0 and result.stdout.endswith(b'\0'),result
    assert (root/'one').read_bytes()==(root/'two').read_bytes()==data
    assert (root/'err').read_bytes()==b'err\0\xff\n' and (root/'count').read_text()=='once\n'
    for bad in ['get < data <<< @saved','get <<< @saved < data','get | cat <<< @saved','get <<< @saved <<< @saved','get <<< @file:saved']:
        assert run(root,bad).returncode and (root/'count').read_text()=='once\n'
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
    definition="fn stop {\ntry sh -c 'exit 37'\ntouch missed\n}\n"
    for action in ['stop','if stop {\ntrue\n} else {\ntouch missed\n}', 'for x in argv {\nstop\ntouch missed\n}', "try sh -c 'exit 37'"]:
        r=run(root,definition+action+'\ntouch missed',['a','b'])
        assert r.returncode==37 and b'try:' in r.stderr and not (root/'missed').exists(),r
    r=run(root,"let x = (printf bad).json()\ntouch missed")
    assert r.returncode==2 and b'JSON' in r.stderr and b'try:' not in r.stderr and not (root/'missed').exists(),r
    r=run(root,'try false || true\ntry yes | head -n 1\nfalse && touch missed\necho ok')
    assert r.stdout==b'y\nok\n' and not (root/'missed').exists(),r
    def check(fd,command,until):
        assert 'try:' in command('try false\\n./missing'.replace('\\n','\n'))
        assert 'next' in command('echo next')
    session(str(root),check)
    print('PASS try failure propagation, conversion errors and REPL recovery')


if __name__=='__main__':
    for test in [dispatch,byte_input,spread,compose,failure]:
        with tempfile.TemporaryDirectory(prefix='rush-composition-') as home:
            test(Path(home))
