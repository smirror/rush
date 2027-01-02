"""Run after cargo build: Enter submits lines; bracketed paste only edits."""
import os
from pathlib import Path
import tempfile
import time
import unittest

import jobs_pty


class Typeahead(unittest.TestCase):
    def check_output(self, until, mode, expected, editing=b''):
        # The editor disables bracketed paste on submission and enables it
        # again before drawing the next prompt. Keep all intervening bytes.
        editing += until(b'\x1b[?2004l')
        self.assertNotIn(b'OUT:', editing)
        framed = until(b'\x1b[?2004h')
        self.assertTrue(framed.startswith(b'\r\n'), framed)
        output = framed[2:]
        print(f'{jobs_pty.RUSH.parent.name} {mode} before={editing.count(b"OUT:")} markers '
              f'after={output!r}', flush=True)
        self.assertEqual(output, expected)
        self.assertNotIn(b'OUT:', until(b'%> '))

    def test_enter(self):
        # Generate OUT: only on execution, never in the editor's input.
        first = b"printf 'O%s:first;' UT | tee -a observed\r"
        # The suffix alone would run printf suffix. The prefix alone would
        # print OUT:-; rather than the combined OUT:printf-suffix;.
        prefix = b"printf 'O%s:%s-%s;' UT "
        rest = b'printf suffix | tee -a observed\r'
        third = b"printf 'O%s:third;' UT | tee -a observed\r"
        for mode in ('batch', 'split', 'delayed'):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as home:
                observed = Path(home) / 'observed'

                def check(fd, command, until):
                    os.write(fd, first + prefix + (rest + third if mode == 'batch' else b''))
                    self.check_output(until, mode, b'OUT:first;')
                    if mode != 'batch':
                        if mode == 'delayed':
                            time.sleep(0.6)
                        self.assertEqual(observed.read_bytes(), b'OUT:first;')
                        os.write(fd, rest)
                    self.check_output(until, mode, b'OUT:printf-suffix;')
                    if mode != 'batch':
                        self.assertEqual(observed.read_bytes(), b'OUT:first;OUT:printf-suffix;')
                        os.write(fd, third)
                    self.check_output(until, mode, b'OUT:third;')

                jobs_pty.session(home, check)
                self.assertEqual(observed.read_bytes(), b'OUT:first;OUT:printf-suffix;OUT:third;')

    def test_bracketed_paste(self):
        with tempfile.TemporaryDirectory() as home:
            observed = Path(home) / 'observed'

            def check(fd, command, until):
                for key, mode, expected in ((b'\x03', 'paste-Ctrl+C', b''),
                                            (b'\r', 'paste-Enter', b'OUT:one;OUT:two;')):
                    os.write(fd, b"\x1b[200~printf 'O%s:one;' UT | tee -a observed\r"
                                 b"printf 'O%s:two;' UT | tee -a observed\r\x1b[201~")
                    editing = until(b'two;')
                    self.assertNotIn(b'\x1b[?2004l', editing)
                    self.assertNotIn(b'OUT:', editing)
                    self.assertFalse(observed.exists())
                    os.write(fd, key)
                    self.check_output(until, mode, expected, editing)
                    if key == b'\x03':
                        self.assertFalse(observed.exists())
                    else:
                        self.assertEqual(observed.read_bytes(), expected)

            jobs_pty.session(home, check)


if __name__ == '__main__':
    if os.environ.get('RUSH_BINARY'):
        jobs_pty.RUSH = Path(os.environ['RUSH_BINARY']).resolve()
    unittest.main()
