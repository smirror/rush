"""Byte records are split on one delimiter, never decoded or implicitly joined."""
from pathlib import Path
import os
import tempfile
from composition_pty import run, tool
from jobs_pty import session


def records(root):
    for kind, sep, payload in [('bytes', b'\n', b'\x00\xff\r'), ('bytes0', b'\0', b'\n\x80\r')]:
        parts = [b'', b'', payload, b'x'*65535, b'y'*65536, b'z'*1048576, b'no delimiter']
        (root/'data').write_bytes(sep.join(parts))
        source = f"for b in stream {kind} cat data {{\nprintf '%s:' $b.len()\ncat <<< $b\n}}"
        r = run(root, source)
        expected = b''.join(str(len(p)).encode()+b':'+p for p in parts)
        assert r.returncode == 0 and r.stdout == expected and not r.stderr, (kind,len(r.stdout),r.stderr[:280])
        (root/'data').write_bytes(payload + sep)
        assert run(root, source).stdout == b'3:'+payload
        (root/'data').write_bytes(b'x'*1048577)
        r = run(root, source)
        assert r.returncode == 2 and not r.stdout and b'1 MiB' in r.stderr
        assert run(root, f'for b in stream {kind} cat data {{\ntrue\n}}').returncode == 2
        # A later bad record must not undo the first or wait for EOF. The
        # producer also holds a full stdin pipe, so cancellation must stop both.
        (root/'data').write_bytes(payload + sep + b'x'*1048577 + sep)
        tool(root, 'hold', 'echo $$ > pid; cat data; exec sleep 10')
        r = run(root, 'let input = cat data\n' + source.replace('cat data', './hold <<< $input.stdout'))
        assert r.returncode == 2 and r.stdout == b'3:'+payload and b'1 MiB' in r.stderr, r
        try:
            os.kill(int((root/'pid').read_text()), 0)
        except ProcessLookupError:
            pass
        else:
            raise AssertionError('oversized producer not reaped')
    (root/'data').write_bytes(bytes(range(256))*513)
    r = run(root, 'for b in stream chunks true {\ntouch wrong\n}')
    assert r.returncode == 0 and not (root/'wrong').exists()
    r = run(root, 'for b in stream chunks cat data {\ncat <<< $b\n}')
    assert r.returncode == 0 and r.stdout == (root/'data').read_bytes()
    r = run(root, 'for b in stream bytes cat data {\ntouch $b\n}')
    assert r.returncode == 2 and not r.stdout
    print('PASS bytes, bytes0, chunks: empty, CR, NUL, invalid UTF-8, 64 KiB and 1 MiB boundaries, unterminated tail')


def preview(root):
    tool(root, 'producer', 'touch launched; printf "\\377\\000"')
    def check(fd, command, until):
        for mode in ('bytes', 'bytes0', 'chunks'):
            os.write(fd, f'\x1b[200~for item in stream {mode} ./producer {{\x1b[201~'.encode())
            until(('64 KiB' if mode == 'chunks' else 'バイト列 1項目1 MiB').encode())
            assert not (root/'launched').exists()
            os.write(fd, b'\x03')
            until(b'\x1b[?2004l')
            until(b'%> ')
        command('for b in stream bytes0 ./producer {\ncat <<< $b > actual\n}')
        assert (root/'actual').read_bytes() == b'\xff'
    session(str(root), check)
    print('PASS binary stream preview inactive, PTY writes exactly one byte on submission')


if __name__ == '__main__':
    for check in [records, preview]:
        with tempfile.TemporaryDirectory(prefix='rush-binary-') as home:
            check(Path(home))
        assert not Path(home).exists()
