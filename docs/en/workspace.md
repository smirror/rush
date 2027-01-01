# Save, compare, and reuse command output

[日本語](../workspace.md) · [Documentation](README.md)

Use `pin` to save a command’s standard output under a name until the current rush session ends. You can compare it with another result or pass it to a new command without running the original command again.

Pinning saves the data, not its position on screen. rush prints results between prompts without clearing the screen or switching to a full-screen view. You can scroll back through results alongside earlier commands.

## Compare file lists

Start `cargo run --bin rush` at the repository root and enter these lines one at a time. This compares the files Git tracks under `src` alone with those under both `src` and `tests`.

```text
pin src_only git ls-files src | sort
pin with_tests git ls-files src tests | sort
pins
recall src_only
compare src_only with_tests
compare --side src_only with_tests
wc -l @file:with_tests
pin dir printf '%s' 'src'
git ls-files @dir
unpin dir
```

### Save and inspect results

`pin NAME COMMAND ...` saves the raw bytes from an external command’s standard output. For a pipeline, it saves standard output from the last stage. Names are 1–64 characters long and may contain ASCII letters, digits, `_`, and `-`. Reusing a name replaces its contents.

You can keep up to 16 pins of up to 4 MiB each. `pins` lists names and byte counts. Use `unpin NAME` to free a slot.

If a built-in such as `pin` or `table` can't write to standard output, for example because the program reading from rush has exited, the built-in returns status 1. If `pin` can't write its confirmation, it leaves any previous result under that name intact. To stop a script on failure, use `try:`, as in `try: table rows json`.

`recall NAME` shows the first 12 lines, up to about 120 bytes per line. It marks omissions with `…`, escapes control characters, and displays lines that are not valid UTF-8 byte by byte. Comparisons and subsequent commands always use the original bytes, regardless of how the preview looks.

### Find differences

- `compare LEFT RIGHT` compares every byte, including data outside the preview. It prints `identical` for a match. Otherwise, it shows the first differing byte’s offset (starting at 0) and nearby excerpts marked `-` and `+`. The comparison itself succeeds even if the contents differ.
- `compare --side LEFT RIGHT` puts the first 12 lines side by side and marks lines whose bytes differ with `≠`. In terminals narrower than 36 columns, it stacks the previews and reports the first difference.
- For a full text diff, use `diff -u @file:src_only @file:with_tests`.

### Pass a result to another command

- **As a string:** Write `@NAME` as a standalone, unquoted argument. The entire UTF-8 string becomes one argument. In the example, `git ls-files @dir` receives `src`. Quote it as `'@NAME'` to pass the literal string `@NAME` instead.
- **As a file:** `@file:NAME` passes the path to a temporary file containing the original bytes. In the example, `wc -l @file:with_tests` counts lines in that file. Use this form for large results, data containing NUL bytes, or data that is not valid UTF-8.

## Import a PNG

Images share the same slots as other pins. rush keeps the original PNG, so you can compare and reuse it even in a terminal that cannot display images.

- **File:** Use `image NAME PATH`.
- **Base64:** Give `image NAME --base64 DATA` a single line of standard Base64. If you paste into the terminal, paste the encoded text. rush does not automatically read an image from the clipboard.
- **macOS clipboard:** rush reads PNG data from the general pasteboard only when you submit `image NAME --clipboard`. It never writes to the pasteboard. If there is no PNG or you are on another OS, use a file or Base64 instead.

To read the clipboard, write both `image` and `--clipboard` directly, without quotes. Aliases, variables, pins, and expansions such as `*` cannot trigger a read even if they produce the same words. To read a file named `--clipboard`, use `image NAME ./--clipboard`.

**Input lines may be saved in history.** Long Base64 strings also make line editing more expensive. Use a regular file path for large images or when you want to keep the image contents out of history.

This example imports a 1 × 1 pixel PNG from Base64, copies it to a file with `cp`, then reads it back. Try it in a directory where `pixel.png` does not already exist.

```text
image clip --base64 iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=
cp @file:clip pixel.png
image disk pixel.png
compare clip disk
recall disk
cmp pixel.png @file:clip
```

Both imports show `68 bytes` and `PNG 1x1`, and `compare` prints `identical`.

`image` checks the PNG signature, the initial IHDR and dimensions, the presence of IDAT and IEND, and chunk lengths. It does not verify CRCs or decode pixels, so a damaged image can pass these checks.

## When the terminal displays an image

For PNGs, `image` and `recall` send image display instructions after the byte count and dimensions only when all of these conditions hold:

- Standard output is a terminal and `TERM` is not `dumb`.
- Either `TERM_PROGRAM=iTerm.app` (iTerm2 OSC 1337) or `TERM=xterm-kitty` (Kitty graphics protocol). iTerm2 may ask for permission to display images.
- Both `TMUX` and `STY` are unset.
- The PNG is at most 256 KiB and measures no more than 4096 pixels in either dimension.

Otherwise, rush shows only the byte count and dimensions. Input, comparison, and reuse work the same way.

The preview occupies at most 32 columns × 8 rows. Its appearance depends on the aspect ratio of terminal cells. rush uses environment variables as hints. It does not query terminal capabilities or confirm that rendering succeeded. The terminal also determines whether images remain in scrollback.

See [interactive use](interactive.md) for prompt controls and [automation examples](automation.md) for using saved results in scripts.
