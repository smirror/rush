# Testing and packaging

[日本語](../distribution.md) · [Documentation](README.md) · [Roadmap](roadmap.md)

These instructions build and test rush from source on macOS and Linux. You don't need to replace your login shell or change your usual settings.

## Run the tests

You'll need stable Rust with rustfmt and Clippy, Python 3.11 or later, Git, Bash, standard Unix utilities and a pseudoterminal (PTY). On Linux, use an environment where PID 1 reaps orphaned processes.

Run these commands from the repository root with `CARGO_TARGET_DIR` and `RUSH_NO_PREVIEW` unset:

```sh
cargo fetch --locked --target "$(rustc -vV | awk '/^host:/{print $2}')"
python3 -B tools/regression.py
```

The first command fetches the dependencies pinned in `Cargo.lock`. The second works offline and stops at the first failure. It runs the following checks:

1. Run rustfmt, `cargo check` for all targets, Clippy with warnings treated as errors, and the Rust tests.
2. Build debug and release binaries. In each build, run two versions of the same aggregation script and compare the arguments, inputs and outputs byte for byte.
3. Run `tests/*_pty.py` against the debug build to exercise keyboard input, redraws and job control.

If your checkout includes commit `79ac004`, `python3 -B tools/check_composition.py` also compares the current debug binary with a build of that revision. This is separate from the regular test suite.

## Measuring startup

Use a real Mac and finish the release build before measuring. Don't run other builds or tests at the same time. This performance target is not a pass/fail criterion on shared CI runners.

```sh
cargo build --release --bins --locked --offline -j 2
mkdir -p target/benchmarks
env -u RUSH_NO_PREVIEW python3 -B tools/bench_gate.py \
  --raw "target/benchmarks/startup-$(date +%Y%m%d-%H%M%S).tsv"
```

Each trial uses a new PTY and an empty home directory. Timing starts just before process creation and ends when the parent receives the first prompt. The benchmark alternates which shell starts first and warms up rush and Bash once each per set.

**All four medians must be at most 4 ms:** one for each of three sets of 61 trials and one for all 183 trials combined. A single set above 4 ms fails the check even if the overall median is lower. Bash is a reference, not part of the pass/fail decision. To run this check after the regression suite, use `python3 -B tools/regression.py --startup`.

Keep individual samples in `target/benchmarks/`, including runs that miss the target. The benchmark won't overwrite an existing file. Keep raw data out of Git and release archives. When sharing results, include the revision, environment, per-set medians, overall median and spread.

## Build an archive

Commit your changes first. Run the commands below on each target OS and CPU. The Linux build targets glibc. The binaries are not guaranteed to work on other CPUs, older operating systems or older versions of libc.

```sh
python3 -B tools/package.py
cd target/dist
shasum -a 256 -c rush-*.tar.gz.sha256
```

This creates `rush-<first 12 characters of the commit ID>-<OS>-<CPU>.tar.gz` and a matching `.sha256` file. Packaging stops if either already exists. The archive contains:

- `bin/rush` and `bin/rush-migrate`
- `BUILD.txt` with the full commit ID and Rust toolchain details
- The Japanese and English guides, the project license and `LICENSE.rustyline` for the bundled Rustyline 14.0.0 library

The packaging script extracts the archive into a temporary directory and checks both binary hashes, the aggregation example, a migrated script and a pipeline containing a function. It doesn't sign, notarize, publish or automatically update the binaries.

When you receive an archive, compare it with a checksum obtained through a trusted channel before extracting it into an empty directory. The checksum alone doesn't authenticate the publisher. From the extracted directory, `bin/rush --check example.rush` checks syntax without running the script. Use `bin/rush example.rush` to run it.

## Test Linux builds from macOS

You need Docker running locally, a trusted local Rust image with Python 3.11 or later, Cargo's default sparse index and cached dependencies for Linux. From the repository root, run:

```sh
python3 -B tools/linux_regression.py --image rust:bookworm --package
```

Omit `--package` to run the tests without creating an archive. Only use `--without-lints` if the image lacks rustfmt and Clippy, and run those checks on macOS instead.

The script copies the committed source and checksum-verified dependencies into a temporary directory. It runs the container with `--init`, no networking and a two-CPU limit. It removes the test container and temporary copies on exit, and returns only the requested artifacts to `target/dist/`. It doesn't start or stop Docker itself.
