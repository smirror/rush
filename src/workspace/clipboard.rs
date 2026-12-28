//! 画像の読み取りは image NAME --clipboard が確定したときだけ。
#[cfg(target_os = "macos")]
use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG};

#[cfg(target_os = "macos")]
fn png(board: &NSPasteboard) -> Result<Vec<u8>, String> {
    // SAFETY: AppKit が提供する不変の型識別子。画像以外の型は要求しない。
    let data = board
        .dataForType(unsafe { NSPasteboardTypePNG })
        .ok_or("image: クリップボードに PNG がありません。PNG ファイルを指定してください")?;
    if data.length() > super::MAX_BYTES {
        return Err(super::TOO_LARGE.into());
    }
    Ok(data.to_vec())
}

#[cfg(target_os = "macos")]
pub(super) fn read() -> Result<Vec<u8>, String> {
    png(&NSPasteboard::generalPasteboard())
}

#[cfg(not(target_os = "macos"))]
pub(super) fn read() -> Result<Vec<u8>, String> {
    Err("image: 直接取り込みは macOS 対応です。PNG パスまたは --base64 を指定してください".into())
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn isolated_mac_pasteboard_matches_file_and_base64() {
    use super::{Engine, Workspace, STANDARD};
    use objc2_foundation::NSData;
    let fixture="iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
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
    let captured = png(&board);
    board.clearContents();
    let mut ws = Workspace::default();
    ws.pin("paste", captured.unwrap()).unwrap();
    ws.image("file", &[path.to_str().unwrap().into()]).unwrap();
    ws.image("data", &["--base64".into(), fixture.into()])
        .unwrap();
    for name in ["paste", "file", "data"] {
        assert_eq!(ws.lookup(name).unwrap(), &bytes);
    }
    dir.close().unwrap();
    assert!(!path.exists());
}
