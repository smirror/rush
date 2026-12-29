use base64::{Engine, engine::general_purpose::STANDARD};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
mod clipboard;
mod session;
mod table;
mod view;
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, IsTerminal, Read},
};

const MAX_PINS: usize = 16;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_INLINE: usize = 256 * 1024;
const TOO_LARGE: &str = "固定できる結果は 4 MiB までです";
const NOT_FOUND: &str = "指定した結果は固定されていません";
const IMAGE_USAGE: &str =
    "usage: image NAME PATH | image NAME --base64 DATA | image NAME --clipboard";

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Workspace {
    pins: BTreeMap<String, Vec<u8>>,
}

impl Workspace {
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.pins.keys()
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.pins.get(name).map(Vec::as_slice)
    }

    fn lookup(&self, name: &str) -> Result<&[u8], String> {
        self.get(name).ok_or_else(|| NOT_FOUND.into())
    }

    pub fn validate_name(&self, name: &str) -> Result<(), String> {
        Self::validate_slot(name, self.pins.len(), self.pins.contains_key(name))
    }

    pub(crate) fn validate_slot(name: &str, count: usize, replacing: bool) -> Result<(), String> {
        if !(1..=64).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err("名前は英数字、_、- の 1〜64 文字で指定してください".into());
        }
        if count >= MAX_PINS && !replacing {
            return Err(format!(
                "固定できる結果は {MAX_PINS} 件までです。unpin NAME で解除してください"
            ));
        }
        Ok(())
    }

    pub fn pin(&mut self, name: &str, data: Vec<u8>) -> Result<(), String> {
        self.validate_name(name)?;
        if data.len() > MAX_BYTES {
            return Err(TOO_LARGE.into());
        }
        let size = data.len();
        self.pins.insert(name.into(), data);
        println!("[pin {name}] {size} bytes");
        Ok(())
    }

    pub fn run(&mut self, command: &crate::parser::Command) -> Option<Result<(), String>> {
        self.dispatch(command, clipboard::read)
    }

    fn dispatch(
        &mut self,
        command: &crate::parser::Command,
        read: impl FnOnce() -> Result<Vec<u8>, String>,
    ) -> Option<Result<(), String>> {
        Some(match (command.program.as_str(), command.args.as_slice()) {
            ("table", [key, format]) => self
                .lookup(key)
                .and_then(|data| table::render(data, format, columns()))
                .map(|text| print!("{text}")),
            ("table", _) => Err("usage: table NAME json|csv".into()),
            ("session", [verb, path]) if command.session_request && verb == "save" => {
                self.save(path.as_ref())
            }
            ("session", [verb, path]) if command.session_request && verb == "restore" => {
                self.restore(path.as_ref())
            }
            ("session", _) => Err("usage: session save|restore PATH（直接指定）".into()),
            ("view", args) => self.view(args),
            ("pins", []) => {
                for (key, data) in &self.pins {
                    println!("{key}: {} bytes", data.len());
                }
                Ok(())
            }
            ("pins", _) => Err("usage: pins".into()),
            ("unpin", [key]) => self
                .pins
                .remove(key)
                .map(|_| ())
                .ok_or_else(|| NOT_FOUND.into()),
            ("unpin", _) => Err("usage: unpin NAME".into()),
            ("recall", [key]) => self.recall(key),
            ("recall", _) => Err("usage: recall NAME".into()),
            ("compare", [left, right]) => self.compare(left, right),
            ("compare", [flag, left, right]) if flag == "--side" => self.side(left, right),
            ("compare", _) => Err("usage: compare [--side] LEFT RIGHT".into()),
            ("image", [key, flag]) if command.clipboard_request && flag == "--clipboard" => self
                .validate_name(key)
                .and_then(|_| read())
                .and_then(|data| self.pin_image(key, data)),
            ("image", [key, input @ ..]) => self.image(key, input),
            ("image", _) => Err(IMAGE_USAGE.into()),
            _ => return None,
        })
    }

    fn recall(&self, key: &str) -> Result<(), String> {
        let data = self.lookup(key)?;
        println!("[{key}] {} bytes", data.len());
        if let Some((width, height)) = png_size(data) {
            show_png(data, width, height);
        } else {
            let mut lines = data.split_inclusive(|&b| b == b'\n');
            for line in lines.by_ref().take(12) {
                println!("{}", excerpt(line.strip_suffix(b"\n").unwrap_or(line), 0));
            }
            if lines.next().is_some() {
                println!("…");
            }
        }
        Ok(())
    }

    fn compare(&self, left: &str, right: &str) -> Result<(), String> {
        let a = self.lookup(left)?;
        let b = self.lookup(right)?;
        let offset = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        if offset == a.len() && offset == b.len() {
            println!("[{left} = {right}] identical ({} bytes)", a.len());
        } else {
            println!("[{left} != {right}] first difference at byte {offset}");
            println!("- {}", excerpt(a, offset));
            println!("+ {}", excerpt(b, offset));
        }
        Ok(())
    }

    fn side(&self, left: &str, right: &str) -> Result<(), String> {
        let a = self.lookup(left)?;
        let b = self.lookup(right)?;
        let width = columns();
        if width < 36 {
            self.recall(left)?;
            self.recall(right)?;
            return self.compare(left, right);
        }
        let col = (width - 5) / 2;
        let row = |l: &str, r: &str, sep: &str| {
            let l = fit(l, col);
            println!(
                "{l}{} {sep} {}",
                " ".repeat(col.saturating_sub(l.width())),
                fit(r, col)
            );
        };
        row(left, right, "│");
        let mut lhs = a.split_inclusive(|&b| b == b'\n');
        let mut rhs = b.split_inclusive(|&b| b == b'\n');
        let show = |line: Option<&[u8]>| {
            line.map_or_else(String::new, |bytes| {
                excerpt(bytes.strip_suffix(b"\n").unwrap_or(bytes), 0)
            })
        };
        for _ in 0..12 {
            let (l, r) = (lhs.next(), rhs.next());
            if l.is_none() && r.is_none() {
                break;
            }
            row(&show(l), &show(r), if l == r { "│" } else { "≠" });
        }
        if lhs.next().is_some() || rhs.next().is_some() {
            println!("…");
        }
        println!("{}", if a == b { "identical" } else { "different" });
        Ok(())
    }

    fn image(&mut self, key: &str, input: &[String]) -> Result<(), String> {
        self.validate_name(key)?;
        let data = match input {
            [flag, encoded] if flag == "--base64" => {
                if encoded.len() > MAX_BYTES.div_ceil(3) * 4 {
                    return Err(TOO_LARGE.into());
                }
                STANDARD
                    .decode(encoded)
                    .map_err(|_| "image: Base64 が不正です")?
            }
            [path] if path != "--base64" => read_image(path).map_err(|e| format!("image: {e}"))?,
            _ => return Err(IMAGE_USAGE.into()),
        };
        self.pin_image(key, data)
    }

    fn pin_image(&mut self, key: &str, data: Vec<u8>) -> Result<(), String> {
        if data.len() > MAX_BYTES {
            return Err(TOO_LARGE.into());
        }
        let (width, height) = png_size(&data).ok_or("image: PNG の形式が不正です")?;
        self.pin(key, data)?;
        show_png(&self.pins[key], width, height);
        Ok(())
    }
}

fn columns() -> usize {
    let mut size = nix::libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCGWINSZ writes a single winsize to a valid mutable address.
    if unsafe { nix::libc::ioctl(1, nix::libc::TIOCGWINSZ, &mut size) } == 0 && size.ws_col > 0 {
        usize::from(size.ws_col).min(240)
    } else {
        80
    }
}

fn fit(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let mut left = width.saturating_sub(1);
    let mut out = String::new();
    for c in text.chars() {
        let Some(n) = left.checked_sub(c.width().unwrap_or(0)) else {
            break;
        };
        left = n;
        out.push(c);
    }
    out.push('…');
    out
}

// 出力を端末の制御列として再生しない。比較では差の手前も最大 40 バイト残す。
fn excerpt(data: &[u8], offset: usize) -> String {
    let start = offset.saturating_sub(40);
    let end = data.len().min(start + 120);
    let text = match std::str::from_utf8(data) {
        Ok(s) => s[s.ceil_char_boundary(start)..s.floor_char_boundary(end)]
            .escape_debug()
            .to_string(),
        Err(_) => data[start..end].escape_ascii().to_string(),
    };
    let prefix = if start == 0 { "" } else { "…" };
    let suffix = if end == data.len() { "" } else { "…" };
    format!("{prefix}{text}{suffix}")
}

fn read_image(path: &str) -> io::Result<Vec<u8>> {
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("通常ファイルを指定してください"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

// シグネチャ、IHDR、データと終端のチャンク境界だけを調べる。画素の復号は端末が行う。
fn png_size(data: &[u8]) -> Option<(u32, u32)> {
    let header = data.strip_prefix(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR")?;
    let width = u32::from_be_bytes(header.get(..4)?.try_into().ok()?);
    let height = u32::from_be_bytes(header.get(4..8)?.try_into().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    let mut chunks = header.get(17..)?;
    let mut has_data = false;
    loop {
        let len = u32::from_be_bytes(chunks.get(..4)?.try_into().ok()?) as usize;
        let kind = chunks.get(4..8)?;
        chunks = chunks.get(len.checked_add(12)?..)?;
        match kind {
            b"IDAT" => has_data |= len > 0,
            b"IEND" => {
                return (len == 0 && has_data && chunks.is_empty()).then_some((width, height));
            }
            _ => (),
        }
    }
}

fn show_png(data: &[u8], width: u32, height: u32) {
    println!("PNG {width}x{height}");
    draw(data, width, height, 100);
}

fn supports_images() -> bool {
    io::stdout().is_terminal()
        && env::var("TERM").as_deref() != Ok("dumb")
        && env::var_os("TMUX").is_none()
        && env::var_os("STY").is_none()
        && (env::var("TERM_PROGRAM").as_deref() == Ok("iTerm.app")
            || env::var("TERM").as_deref() == Ok("xterm-kitty"))
}

fn draw(data: &[u8], width: u32, height: u32, pct: u32) -> bool {
    if !supports_images() || data.len() > MAX_INLINE || width > 4096 || height > 4096 {
        return false;
    }
    let cols = ((16 * width / height).clamp(1, 32) * pct / 100).clamp(1, columns().max(1) as u32);
    let rows = ((16 * height / width).clamp(1, 8) * pct / 100)
        .max(1)
        .min((cols * height / (2 * width)).max(1));
    let encoded = STANDARD.encode(data);
    if env::var("TERM_PROGRAM").as_deref() == Ok("iTerm.app") {
        println!(
            "\x1b]1337;File=inline=1;size={};width={cols};height={rows};preserveAspectRatio=1:{encoded}\x07",
            data.len()
        );
        return true;
    }
    if env::var("TERM").as_deref() != Ok("xterm-kitty") {
        return false;
    }
    let mut remaining = encoded.as_str();
    let params = format!("a=T,f=100,c={cols},r={rows},");
    let mut header = params.as_str();
    // Kitty graphics protocol: q=2 で応答を抑制し、次の入力に混ざらないようにする。
    while !remaining.is_empty() {
        let (chunk, rest) = remaining.split_at(4096.min(remaining.len()));
        let more = u8::from(!rest.is_empty());
        print!("\x1b_G{header}q=2,m={more};{chunk}\x1b\\");
        header = "";
        remaining = rest;
    }
    println!();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(program: &str, args: Vec<String>) -> crate::parser::Command {
        crate::parser::Command {
            program: program.into(),
            args,
            ..Default::default()
        }
    }

    #[test]
    fn failed_replacement_keeps_original_bytes() {
        let mut ws = Workspace::default();
        assert!(ws.run(&command("cat", vec![])).is_none());
        assert!(ws.pin("bad\x1b", vec![]).is_err());
        ws.pin("raw", vec![0, 255]).unwrap();
        assert!(ws.pin("raw", vec![0; MAX_BYTES + 1]).is_err());
        let truncated = STANDARD.encode(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR");
        assert!(
            ws.run(&command(
                "image",
                vec!["raw".into(), "--base64".into(), truncated]
            ))
            .unwrap()
            .is_err()
        );
        assert_eq!(ws.get("raw"), Some([0, 255].as_slice()));
    }

    #[test]
    fn full_workspace_allows_replacement_and_removal() {
        let mut ws = Workspace::default();
        for i in 0..MAX_PINS {
            ws.pin(&i.to_string(), vec![]).unwrap();
        }
        assert!(ws.pin("extra", vec![]).is_err());
        ws.pin("0", b"updated".to_vec()).unwrap();
        assert_eq!(ws.get("0"), Some(b"updated".as_slice()));
        ws.run(&command("unpin", vec!["0".into()]))
            .unwrap()
            .unwrap();
        ws.pin("extra", vec![]).unwrap();
    }

    #[test]
    fn excerpts_are_safe_even_at_multibyte_boundaries() {
        let line = format!("a{}\x1b[2J", "猫".repeat(100));
        assert!(excerpt(line.as_bytes(), 0).ends_with("猫…"));
        let tail = excerpt(line.as_bytes(), line.len());
        assert!(tail.starts_with("…猫") && !tail.contains('\x1b'));
        assert_eq!(excerpt(b"\xff\x1b", 0), r"\xff\x1b");
    }
}
