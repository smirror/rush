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


if __name__=='__main__':
    for test in [dispatch]:
        with tempfile.TemporaryDirectory(prefix='rush-composition-') as home:
            test(Path(home))
