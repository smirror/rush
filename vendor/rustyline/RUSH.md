# Rustyline 14.0.0 in rush

Source: `rustyline-14.0.0.crate` from crates.io, MIT (see `LICENSE`).
SHA-256 from the previous `Cargo.lock`:
`7803e8936da37efd9b6d4478277f4b2b9bb5cdb37a113e8d63222e58da647e63`.

This directory contains the upstream `src/`, normalized `Cargo.toml` and license only (trailing blank line removed from the license). The manifest disables publication and drops references to the omitted examples and README. `src/completion.rs` and `src/history.rs` spell out elided lifetimes for the current compiler.

The behavioral patch is in `src/tty/unix.rs` and `src/lib.rs`. On Unix, when Emacs self-insertion appends to the line and another printable ASCII byte is **already in the editor's buffer**, keep decoding and editing each character, including undo bookkeeping, but defer the full preview and repaint until the end of that run. No read-ahead, sleep, input injection, key substitution, or dependency on the text of a command. The buffer is private to the editor; an application-level hint callback cannot distinguish a burst from the last character before a pause. The default upstream path is kept for single keys. No redisplay is deferred across a control, escape, or multibyte lead byte.

On upgrade, compare against the verified source archive, check whether upstream can do this directly, and remove the patch if possible. Run `tests/automation_pty.py` (redraw volume, final preview, UTF-8, single key, control keys and exact submitted bytes) and the full regression and distribution checks in `docs/distribution.md`. The distribution includes the original license as `LICENSE.rustyline`.
