"""Session names are Tab-only metadata, not executable suggestions."""
from pathlib import Path
import tempfile

from automation_pty import redraw
from jobs_pty import session


def names(home):
    root = Path(home)
    (root / '$absent_file').touch()
    (root / 'literal $demo_arg').touch()

    def check(fd, command, until):
        command('suggest off')
        command("let demo_arg = 'PRIVATE-BODY-value'")
        command('fn demo_run value {\nprintf PRIVATE-BODY-function > marker\n}')

        # Check the entire edit for leaks (redraw), then just the final repaint
        # for replacement boundaries. Cancel rather than executing the input.
        for keys, expected in [
            ('demo_r', 'demo_r'),
            ('echo $demo_a', 'echo $demo_a'),
            ('demo_r\t', 'demo_run'),
            ('demo_run $demo_a\t', 'demo_run $demo_arg'),
            ('echo 猫\nlet x = (demo_r\t $demo_a\t', 'let x = (demo_run $demo_arg'),
            ('let copy = $demo_a\t', 'let copy = $demo_arg'),
            ('echo x | demo_r\t', 'echo x | demo_run'),
            ('echo demo_r\tZ', 'echo demo_rZ'),
            ('echo $absent_\tZ', 'echo $absent_Z'),
            ("echo '$demo_a\tZ", "echo '$demo_aZ"),
            ('echo \\$demo_a\tZ', r'echo \$demo_aZ'),
            ('cat literal\t', r'cat literal\ \$demo_arg'),
        ]:
            frame = redraw(fd, until, keys)
            assert expected in frame, (keys, frame)
            if '\t' not in keys:
                assert 'demo_run' not in frame and 'demo_arg' not in frame, frame
        command('if true {', False)
        until(b'... ')
        frame = redraw(fd, until, '  let x = (demo_r\t $demo_a\t')
        assert 'let x = (demo_run $demo_arg' in frame, frame
        assert not (root / 'marker').exists()

    session(home, check)
    print('PASS: session name Tab, multiline and nested calls, literals and no disclosure')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as home:
        names(home)
