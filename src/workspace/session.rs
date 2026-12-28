//! An explicit, private snapshot of pin data only. No executable commands,
//! environment, history, jobs or paths are restored from this format.
use super::{Workspace, MAX_BYTES, MAX_PINS};
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

const MAGIC: &[u8] = b"RUSHPINS\x01";
const MAX_SIZE: usize = MAGIC.len() + 1 + MAX_PINS * (1 + 64 + 4 + MAX_BYTES) + 4;
const INVALID: &str = "session: データが破損しているか形式が異なります";

impl Workspace {
    fn encode(&self) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.push(self.pins.len() as u8);
        for (key, data) in &self.pins {
            bytes.push(key.len() as u8);
            bytes.extend_from_slice(key.as_bytes());
            bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
            bytes.extend_from_slice(data);
        }
        bytes.extend_from_slice(&crc32fast::hash(&bytes).to_le_bytes());
        bytes
    }
    pub(super) fn save(&self, path: &Path) -> Result<(), String> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        temp.write_all(&self.encode())
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        temp.persist_noclobber(path)
            .map_err(|e| format!("session: 保存できません（上書き不可）: {}", e.error))?;
        Ok(())
    }
    pub(super) fn restore(&mut self, path: &Path) -> Result<(), String> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
            .open(path)
            .map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        // SAFETY: geteuid has no arguments or preconditions.
        if !meta.is_file()
            || meta.mode() & 0o077 != 0
            || meta.uid() != unsafe { nix::libc::geteuid() }
        {
            return Err("session: 自分だけが読める通常ファイルが必要です".into());
        }
        if meta.len() > MAX_SIZE as u64 {
            return Err(INVALID.into());
        }
        let mut buf = vec![];
        file.take(MAX_SIZE as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|e| e.to_string())?;
        self.merge(&buf)
    }
    fn merge(&mut self, bytes: &[u8]) -> Result<(), String> {
        if !(MAGIC.len() + 5..=MAX_SIZE).contains(&bytes.len()) {
            return Err(INVALID.into());
        }
        let (payload, checksum) = bytes.split_at(bytes.len() - 4);
        if crc32fast::hash(payload).to_le_bytes() != checksum {
            return Err(INVALID.into());
        }
        let mut input = payload.strip_prefix(MAGIC).ok_or(INVALID)?;
        let count = input.split_off_first().ok_or(INVALID)?.to_owned() as usize;
        if count + self.pins.len() > MAX_PINS {
            return Err("session: 固定件数の上限を超えます".into());
        }
        let mut staged = Workspace::default();
        for _ in 0..count {
            let key_len = *input.split_off_first().ok_or(INVALID)? as usize;
            let key = std::str::from_utf8(input.split_off(..key_len).ok_or(INVALID)?)
                .map_err(|_| INVALID)?;
            staged.validate_name(key)?;
            if self.pins.contains_key(key) || staged.pins.contains_key(key) {
                return Err(format!("session: 名前が重複しています: {key}"));
            }
            let n = u32::from_le_bytes(input.split_off(..4).ok_or(INVALID)?.try_into().unwrap())
                as usize;
            if n > MAX_BYTES {
                return Err(super::TOO_LARGE.into());
            }
            staged.pins.insert(
                key.to_owned(),
                input.split_off(..n).ok_or(INVALID)?.to_vec(),
            );
        }
        if !input.is_empty() {
            return Err(INVALID.into());
        }
        self.pins.append(&mut staged.pins);
        Ok(())
    }
}

#[test]
fn invalid_snapshot_cannot_partially_merge() {
    let mut source = Workspace::default();
    source.pin("first", vec![255]).unwrap();
    source.pin("last", vec![0, 1]).unwrap();
    let mut dest = Workspace::default();
    dest.pin("last", vec![2]).unwrap();
    let mut buf = source.encode();
    assert!(dest.merge(&buf).is_err());
    assert!(dest.get("first").is_none());
    buf[MAGIC.len() + 1] ^= 1;
    assert!(dest.merge(&buf).is_err());
    for i in 1..MAX_PINS {
        dest.pin(&i.to_string(), vec![]).unwrap();
    }
    assert!(dest.merge(&source.encode()).is_err());
    assert_eq!(dest.get("last"), Some([2].as_slice()));
}
