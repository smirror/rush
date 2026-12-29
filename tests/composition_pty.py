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


if __name__=='__main__':
    for test in [dispatch,byte_input]:
        with tempfile.TemporaryDirectory(prefix='rush-composition-') as home:
            test(Path(home))
