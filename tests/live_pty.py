"""Enter を送らず、対話中の補完・診断・再編集と副作用の有無を確認する。"""

import fcntl
import os
from pathlib import Path
import signal
import struct
import tempfile
import termios


def timeout(*_):
    raise TimeoutError("入力中の応答がありません")


def check(binary, home):
    # 実際の通信や削除を試さず、PATH からの起動だけでも検出する。
    (home / '.rushrc').write_text("alias la='ls -la'\nalias remove='rm -rf'\nalias rm='rm -i'\nalias saveit='pin result'\n")
    for name in ("chmod", "rm", "curl", "read", "mystery", "cat", "ls", "grep", "gzip", "jq", "find", "git"):
        probe = home / name
        probe.write_text("#!/bin/sh\n: > ran\n")
        probe.chmod(0o700)
    victim = home / "victim"
    victim.write_text("original")
    victim.chmod(0o600)
    os.mkfifo(home / "fifo")  # 入力先を開いてしまうと次の編集に応答できない。
    pid, fd = os.forkpty()
    if not pid:
        try:
            os.chdir(home)
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 240, 0, 0))
            env = dict(HOME=str(home), TMPDIR=str(home), PATH=str(home), TERM="xterm-256color", LANG="en_US.UTF-8")
            os.execve(binary, [binary], env)
        finally:
            os._exit(127)

    def expect(text):
        data = b""
        while text.encode() not in data:
            chunk = os.read(fd, 4096)
            if not chunk:
                raise EOFError(text)
            data += chunk
            if b"\x1b[6n" in data:
                os.write(fd, b"\x1b[1;1R")
                data = data.replace(b"\x1b[6n", b"")

    try:
        signal.alarm(8)
        expect("%> ")
        for keys, hint in [
            ("ch\t 75\t victim", '755 → rwxr-xr-x 対象: ["victim"]'),
            ("rm -rf victim >victim", 'rm → "rm": 再帰削除（確認なし指定） 対象: ["victim"] > "victim"（上書き）'),
            ('/bin/rm -rf victim', '[警告: 再帰削除] 再帰削除（確認なし指定） 対象: ["victim"]'),
            ('./rm -ri victim', '[警告: 再帰削除] 再帰削除（確認指定） 対象: ["victim"]'),
            ('pin result /bin/rm -rf victim', '[警告: 再帰削除] pin（結果を固定）: 再帰削除（確認なし指定） 対象: ["victim"]'),
            ('pin result rm -rf victim', '[警告: 再帰削除] pin（結果を固定）: rm → "rm": 再帰削除（確認なし指定） 対象: ["victim"]'),
            ('pin result remove -i victim', '[警告: 再帰削除] pin（結果を固定）: remove → "rm": 再帰削除（確認指定） 対象: ["victim"]'),
            ('saveit remove -i victim', '[警告: 再帰削除] saveit → pin（結果を固定）: remove → "rm": 再帰削除（確認指定） 対象: ["victim"]'),
            ('pin result gzip -c fifo | jq .', '[型注意: gzip → JSON]'),
            ('let result = rm -rf victim', '[警告: 再帰削除] rm → "rm": 再帰削除（確認なし指定） 対象: ["victim"]'),
            ('let job = spawn rm -rf victim', '[警告: 再帰削除] rm → "rm": 再帰削除（確認なし指定） 対象: ["victim"]'),
            ('let job = spawn remove -i victim', '[警告: 再帰削除] remove → "rm": 再帰削除（確認指定） 対象: ["victim"]'),
            ('let ok = (/bin/rm -rf -i victim).status', '[警告: 再帰削除] 再帰削除（確認指定） 対象: ["victim"]'),
            ('let check = (./rm -r --unknown victim).text()', '[警告: 再帰削除] 再帰削除（確認動作は不明） 対象: ["victim"]'),
            ('let rows = (gzip -c fifo | jq .).text()', '[型注意: gzip → JSON]'),
            ("rm -i -rf victim", '再帰削除（確認なし指定） 対象: ["victim"]'),
            ("rm -rf -i victim", '再帰削除（確認指定） 対象: ["victim"]'),
            ("rm --unknown victim", '削除（確認動作は不明） 対象: ["victim"]'),
            ("rm -- -rf", '削除（確認指定） 対象: ["-rf"]'),
            ("curl x|read|mystery >>out", '作用不明 >> "out"（追記）'),
            ("cat <fifo |", "右側にコマンドが必要です"),
            ("rm new", '削除（確認指定） 対象: ["new"]'),
            ("ls", '一覧表示（現在のディレクトリ）'),
            ("ls -la", '隠しファイルを含む・詳細'),
            ("la", 'la → "ls": 一覧表示・隠しファイルを含む・詳細'),
            ("remove victim", '再帰削除（確認なし指定） 対象: ["victim"]'),
            ("remove -i victim | grep x", '再帰削除（確認指定） 対象: ["victim"] | 一致行を抽出'),
            ("ls | grep -in xyz", '[テキスト] 一致行を抽出・大小文字無視・行番号'),
            ("gzip -c fifo | grep x", '[型注意: gzip → テキスト]'),
            ("jq . | jq .", '[JSON]'),
            ("gzip --stdout fifo | jq .", '[型注意: gzip → JSON]'),
            ("remove victim >out", '[警告: 再帰削除] [警告: 上書き] remove → "rm": 再帰削除（確認なし指定） 対象: ["victim"] > "out"'),
            ("find . -delete", '[警告: 検索結果を削除]'),
            ("git reset --hard", '[警告: 変更を破棄]'),
            ("curl -o victim", '通信・ファイル書き込み'),
        ]:
            os.write(fd, b"\x15" + keys.encode())  # Ctrl+U で前の行を消す。
            expect(hint)
        assert victim.read_text() == "original" and victim.stat().st_mode & 0o777 == 0o600
        assert not (home / "ran").exists() and not (home / "out").exists()
    finally:
        signal.alarm(0)
        os.close(fd)
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        os.waitpid(pid, 0)


if __name__ == "__main__":
    signal.signal(signal.SIGALRM, timeout)
    with tempfile.TemporaryDirectory(prefix="rush-live-") as tmp:
        check(Path("target/debug/rush").resolve(strict=True), Path(tmp).resolve())
    assert not Path(tmp).exists()
    print("live PTY: OK")
