//! 画像の読み取りは image NAME --clipboard が確定したときだけ。
#[cfg(all(test, target_os = "macos"))]
use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG};

#[cfg(target_os = "macos")]
mod appkit;

#[cfg(all(test, target_os = "macos"))]
fn png(board: &NSPasteboard) -> Result<Vec<u8>, String> {
    // SAFETY: the private board is retained for the duration of the call.
    unsafe { appkit::capture(Some(std::ptr::from_ref(board).cast_mut().cast())) }
}

#[cfg(target_os = "macos")]
pub(super) fn read() -> Result<Vec<u8>, String> {
    // SAFETY: no borrowed object; the board is obtained inside the pool.
    unsafe { appkit::capture(None) }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn read() -> Result<Vec<u8>, String> {
    Err("image: 直接取り込みは macOS 対応です。PNG パスまたは --base64 を指定してください".into())
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn isolated_mac_pasteboard_matches_file_and_base64() {
    use super::{Engine, STANDARD, Workspace};
    use objc2_foundation::NSData;
    let fixture = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let bytes = STANDARD.decode(fixture).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.png");
    std::fs::write(&path, &bytes).unwrap();
    let board = NSPasteboard::pasteboardWithUniqueName();
    assert!(png(&board).is_err());
    assert!(
        board.setData_forType(Some(&NSData::with_bytes(&bytes)), unsafe {
            NSPasteboardTypePNG
        })
    );
    let mut ws = Workspace::default();
    let cmd = crate::parser::parse("image paste --clipboard")
        .unwrap()
        .remove(0)
        .resolve(true, Ok)
        .unwrap()
        .commands
        .remove(0);
    let captured = ws.dispatch(&cmd, || png(&board));
    board.clearContents();
    captured.unwrap().unwrap();
    ws.image("file", &[path.to_str().unwrap().into()]).unwrap();
    ws.image("data", &["--base64".into(), fixture.into()])
        .unwrap();
    for name in ["paste", "file", "data"] {
        assert_eq!(ws.lookup(name).unwrap(), &bytes);
    }
    dir.close().unwrap();
    assert!(!path.exists());
}

#[cfg(test)]
#[test]
fn only_explicit_clipboard_flag_reads() {
    use super::{Engine, STANDARD, Workspace};
    use crate::{parser, settings};
    // Run in a child to keep the working directory of parallel tests unchanged.
    const KEY: &str = "RUSH_TEST_CLIPBOARD_FIXTURE";
    if std::env::var_os(KEY).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "workspace::clipboard::only_explicit_clipboard_flag_reads",
            ])
            .current_dir(dir.path())
            .env(KEY, "1")
            .status()
            .unwrap();
        assert!(result.success());
        dir.close().unwrap();
        return;
    }
    let bytes=STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=").unwrap();
    let mut file = std::fs::File::create_new("--clipboard").unwrap();
    std::io::Write::write_all(&mut file, &bytes).unwrap();
    drop(file);
    #[cfg(target_os = "macos")]
    let board = NSPasteboard::pasteboardWithUniqueName();
    #[cfg(target_os = "macos")]
    assert!(board.setData_forType(
        Some(&objc2_foundation::NSData::with_bytes(&bytes)),
        unsafe { NSPasteboardTypePNG }
    ));
    let mut ws = Workspace::default();
    let aliases = settings::Aliases::from([("img".into(), vec!["image".into()])]);
    let reads = std::cell::Cell::new(0);
    let read = || {
        reads.set(reads.get() + 1);
        #[cfg(target_os = "macos")]
        {
            png(&board)
        }
        #[cfg(not(target_os = "macos"))]
        {
            Ok(bytes.clone())
        }
    };
    // Exercise the same discovery → parser → dispatch path as a fuzzy Tab.
    let paths = crate::completion::candidates(
        "",
        ",clp",
        crate::completion::Position::Argument {
            home: None,
            dirs_only: false,
        },
        std::time::Instant::now(),
    );
    assert_eq!(paths, ["./--clipboard"]);
    let completed = parser::parse(&format!("image test {}", paths[0]))
        .unwrap()
        .remove(0)
        .resolve(true, Ok)
        .unwrap()
        .commands
        .remove(0);
    assert!(!completed.clipboard_request);
    ws.dispatch(&completed, read).unwrap().unwrap();
    assert_eq!(reads.get(), 0);
    assert_eq!(ws.lookup("test").unwrap(), bytes);
    for line in [
        "image test *",
        "image test --clip*",
        "image test '--clipboard'",
        "image test $flag",
        "image test @pin",
        "img test --clipboard",
        "image test --clipboard",
    ] {
        let mut cmd = parser::parse(line)
            .unwrap()
            .remove(0)
            .resolve(true, |arg| {
                Ok(if matches!(arg.as_str(), "$flag" | "@pin") {
                    "--clipboard".into()
                } else {
                    arg
                })
            })
            .unwrap()
            .commands
            .remove(0);
        crate::dispatch::resolve(&cmd.program, &aliases, |_| false)
            .apply(&mut cmd)
            .unwrap();
        assert_eq!(cmd.args, ["test", "--clipboard"], "{line}");
        ws.dispatch(&cmd, read).unwrap().unwrap();
        assert_eq!(
            reads.get(),
            usize::from(line == "image test --clipboard"),
            "{line}"
        );
        assert_eq!(ws.lookup("test").unwrap(), bytes);
    }
    #[cfg(target_os = "macos")]
    board.clearContents();
}
