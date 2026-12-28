//! Tab でのみ、既知のローカルマウント上のディレクトリを浅く調べる。
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

/// mount table は Tab ごとに読み直す。ネットワークや自動マウントに
/// stat で問い合わせない。判定不能時は固定候補だけにする。
#[cfg(target_os = "macos")]
fn mounts() -> Vec<(PathBuf, bool)> {
    use nix::libc::{self, statfs};
    use std::{
        ffi::{CStr, OsStr},
        os::unix::ffi::OsStrExt,
    };
    let mut buf = Vec::<statfs>::with_capacity(512);
    // SAFETY: getfsstat は確保した領域に最大容量まで構造体を書き込む。
    // MNT_NOWAIT はマウントごとの再問い合わせを行わない。
    unsafe {
        let n = libc::getfsstat(
            buf.as_mut_ptr(),
            (buf.capacity() * size_of::<statfs>()) as i32,
            libc::MNT_NOWAIT,
        );
        if n <= 0 || n as usize >= buf.capacity() {
            return vec![];
        }
        buf.set_len(n as usize);
        buf.iter()
            .map(|m| {
                let path = CStr::from_ptr(m.f_mntonname.as_ptr()).to_bytes();
                let kind = CStr::from_ptr(m.f_fstypename.as_ptr()).to_bytes();
                (
                    PathBuf::from(OsStr::from_bytes(path)),
                    m.f_flags & libc::MNT_LOCAL as u32 != 0
                        && matches!(kind, b"apfs" | b"hfs" | b"tmpfs"),
                )
            })
            .collect()
    }
}

#[cfg(target_os = "linux")]
fn mounts() -> Vec<(PathBuf, bool)> {
    use std::io::Read;
    let Ok(file) = fs::File::open("/proc/self/mountinfo") else {
        return vec![];
    };
    let mut text = String::new();
    if file.take(262145).read_to_string(&mut text).is_err() || text.len() > 262144 {
        return vec![];
    }
    text.lines()
        .map(|line| {
            let (left, right) = line.split_once(" - ")?;
            let path = left
                .split_whitespace()
                .nth(4)?
                .replace("\\040", " ")
                .replace("\\011", "\t")
                .replace("\\012", "\n")
                .replace("\\134", "\\");
            Some((
                PathBuf::from(path),
                matches!(
                    right.split_whitespace().next()?,
                    "ext2" | "ext3" | "ext4" | "btrfs" | "xfs" | "tmpfs" | "overlay" | "zfs"
                ),
            ))
        })
        .collect::<Option<_>>()
        .unwrap_or_default()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn mounts() -> Vec<(PathBuf, bool)> {
    vec![]
}

struct Search {
    mounts: Vec<(PathBuf, bool)>,
    start: Instant,
    remaining: usize,
}
impl Search {
    fn allowed(&self, path: &Path) -> bool {
        self.mounts
            .iter()
            .filter(|(root, _)| path.starts_with(root))
            .max_by_key(|(root, _)| root.as_os_str().len())
            .is_some_and(|(_, local)| *local)
    }
    fn expired(&self) -> bool {
        self.remaining == 0 || self.start.elapsed() > Duration::from_millis(30)
    }
    fn local_path(&self, absolute: &Path, depth: usize) -> Option<PathBuf> {
        if depth > 8 || !absolute.is_absolute() {
            return None;
        }
        let mut path = PathBuf::from("/");
        let mut parts = absolute.components();
        while let Some(part) = parts.next() {
            match part {
                Component::Normal(name) => {
                    path.push(name);
                    if self.expired() || !self.allowed(&path) {
                        return None;
                    }
                    if fs::symlink_metadata(&path).ok()?.is_symlink() {
                        let mut target = path.parent()?.join(fs::read_link(&path).ok()?);
                        if !parts.as_path().as_os_str().is_empty() {
                            target.push(parts.as_path());
                        }
                        return self.local_path(&target, depth + 1);
                    }
                }
                Component::ParentDir => {
                    path.pop();
                }
                _ => (),
            }
        }
        self.allowed(&path).then_some(path)
    }
    fn list(
        &mut self,
        dir: &Path,
        prefix: &str,
        command: bool,
        dirs_only: bool,
        results: &mut BTreeSet<String>,
    ) {
        let Ok(cwd) = std::env::current_dir() else {
            return;
        };
        let Some(dir) = self.local_path(&cwd.join(dir), 0) else {
            return;
        };
        let Ok(entries) = fs::read_dir(&dir) else {
            return;
        };
        for entry in entries.take(4096) {
            if self.expired() || results.len() >= 100 {
                break;
            }
            self.remaining -= 1;
            let Ok(entry) = entry else { continue };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !name.starts_with(prefix)
                || name.chars().any(char::is_control)
                || (name.starts_with('.') && !prefix.starts_with('.'))
                || !self.allowed(&entry.path())
            {
                continue;
            }
            let Ok(mut meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.is_symlink() {
                let Some(target) = self.local_path(&entry.path(), 0) else {
                    continue;
                };
                let Ok(resolved) = fs::symlink_metadata(target) else {
                    continue;
                };
                meta = resolved;
            }
            if command {
                if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
                    continue;
                }
            } else if dirs_only && !meta.is_dir() {
                continue;
            }
            results.insert(if meta.is_dir() {
                format!("{name}/")
            } else {
                name
            });
        }
    }
}

fn escape(text: &str) -> String {
    let mut escaped = String::new();
    for c in text.chars() {
        if c.is_whitespace() || "\\\"'|&;<>$@*?[]".contains(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

pub fn candidates(
    path: &str,
    prefix: &str,
    command: bool,
    dirs_only: bool,
    start: Instant,
) -> Vec<String> {
    if prefix.is_empty() || prefix.contains(['\'', '"', '\\']) {
        return vec![];
    }
    let mut search = Search {
        mounts: mounts(),
        start,
        remaining: 8192,
    };
    let mut names = BTreeSet::new();
    let (base, part) = prefix.split_at(prefix.rfind('/').map_or(0, |i| i + 1));
    if command && base.is_empty() {
        for dir in std::env::split_paths(path).take(32) {
            if search.expired() {
                break;
            }
            search.list(&dir, part, true, false, &mut names);
        }
    } else {
        search.list(Path::new(base), part, false, dirs_only, &mut names);
    }
    names
        .into_iter()
        .map(|s| escape(&format!("{base}{s}")))
        .collect()
}
