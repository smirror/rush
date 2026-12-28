"""Opt-in static, window-only macOS verification. Never capture the desktop."""
from pathlib import Path
import os
import pty
import re
import struct
import subprocess
import tempfile
import threading
from check_terminals import png, verify, colors, run, marked_window


def frame_size(root):
    # Ask the same binary what size our one local fixture has. No terminal
    # emulator receives these bytes and no clipboard is involved.
    master, slave = pty.openpty()
    try:
        env = dict(HOME=str(root), TMPDIR=str(root), PATH='/bin:/usr/bin',
                   TERM='xterm-256color', TERM_PROGRAM='iTerm.app')
        output = bytearray()
        def drain():
            while True:
                chunk = os.read(master, 8192)
                if not chunk:
                    break
                output.extend(chunk)
        reader = threading.Thread(target=drain, daemon=True)
        reader.start()
        try:
            proc = subprocess.run([Path('target/debug/rush').resolve(), 'view.rush'], env=env,
                                  cwd=root, stdout=slave, timeout=5, check=True)
        finally:
            os.close(slave)
            reader.join(2)
        assert not reader.is_alive()
        sizes = re.findall(rb'File=inline=1;size=(\d+);', output)
        assert proc.returncode == 0 and len(sizes)==1 and b'FINISHED' in output
        return int(sizes[0])
    finally:
        os.close(master)


def inspect(shot):
    colors(shot)  # Convert the captured window to BMP.
    bmp = shot.with_suffix('.bmp').read_bytes()
    start, = struct.unpack_from('<I',bmp,10)
    w,h = struct.unpack_from('<ii',bmp,18)
    step = struct.unpack_from('<H',bmp,28)[0] // 8
    stride = (w*step+3)//4*4
    sums = [0,0]
    totals = [0,0]
    for row in range(abs(h)):
        for x in range(w):
            i=start+stride*row+x*step
            b,g,r=bmp[i:i+3]
            if r>190 and g<95 and b>120:
                idx=0
            elif r<95 and g>160 and b<145:
                idx=1
            else:
                continue
            sums[idx]+=x
            totals[idx]+=1
    centers=[s//max(1,n) for s,n in zip(sums,totals)]
    text=run('tesseract',shot,'stdout','--psm','6')
    if 'FINISHED' not in text or '96x48' not in text:
        text+='\n'+run('tesseract',shot,'stdout','--psm','11')
    if shot.stem.endswith('-fallback'):
        # OCR can miss the digits. Verify both sizes independently in the
        # exact test window's screen buffer, not in the launch script or PTY.
        window, = marked_window(shot.stem)
        result=run('osascript','-e','tell application id "com.googlecode.iterm2"',
                   '-e',f'set buf to contents of current session of window id {window}',
                   '-e','return (buf contains "L: left") and (buf contains "R: right") and (buf contains "PNG 96x48") and (buf contains "[text only]")',
                   '-e','end tell')
        assert result=='true'
        print('fallback buffer: both labels, PNG 96x48 and text only',flush=True)
    print('pixels',totals,'x-centers',centers,'end', 'FINISHED' in text,
          'dimensions','96x48' in text,'text only','text only' in text,flush=True)
    assert 'FINISHED' in text
    return totals, centers, text


def check(root, fallback_only=False):
    (root/'a.png').write_bytes(png((246,24,175)))
    (root/'b.png').write_bytes(png((24,222,90)))
    areas=[]
    for case,cmd in [('small','view left 50'),('large','view left 125'),
                     ('pair','view --side left right'),('fallback','view --side left right')]:
        if fallback_only and case!='fallback':
            continue
        (root/'view.rush').write_text('echo RUSH FRAME\npin left cat a.png\npin right cat b.png\n'+cmd+'\necho FINISHED\n')
        size=0 if case=='fallback' else frame_size(root)
        print(case, 'fixture bytes',size,flush=True)
        totals,centers,text=verify(root,True,case=case,size=size,inspect=inspect)
        assert not marked_window(root.name+'-'+case), 'temporary test window still present'
        if case=='fallback':
            assert max(totals)<500 and 'PNG' in text and 'text only' in text
        elif case=='pair':
            assert min(totals)>500 and centers[1]>centers[0]+50
        else:
            assert totals[0]>500 and totals[1]<500
            areas.append(totals[0])
    if not fallback_only:
        assert areas[1]>areas[0]*3


if __name__=='__main__':
    with tempfile.TemporaryDirectory(prefix='rush-view-') as home:
        check(Path(home))
    assert not Path(home).exists()
    print('PASS: zoom, side by side, iTerm2 with image protocol disabled, cleanup')
