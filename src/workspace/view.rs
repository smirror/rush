//! A display-only PNG contact sheet. Keep original pins byte-for-byte intact.
use super::{MAX_INLINE, Workspace, columns, png_size};
use crate::helper::outln;
use png::{BitDepth, ColorType, Transformations};
const W: usize = 240;
const H: usize = 120;
const INVALID: &str = "view: PNG をデコードできません";
const USAGE: &str = "usage: view NAME 25..200 | view --side LEFT RIGHT";

impl Workspace {
    pub(super) fn view(&self, args: &[String]) -> Result<(), String> {
        let image = |key: &str| -> Result<_, String> {
            let data = self.lookup(key)?;
            let (w, h) = png_size(data).ok_or(INVALID)?;
            if w > 4096 || h > 4096 || data.len() > MAX_INLINE {
                return Err("view: 4096×4096、256 KiB までです".into());
            }
            Ok((data, w, h))
        };
        match args {
            [name, scale] => {
                let pct = scale
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (25..=200).contains(n))
                    .ok_or(USAGE)?;
                let (data, w, h) = image(name)?;
                outln!("{name}: PNG {w}x{h} {pct}%")?;
                if !super::draw(data, w, h, pct)? {
                    outln!("[text only] {} bytes", data.len())?;
                }
            }
            [flag, left, right] if flag == "--side" => {
                let (a, aw, ah) = image(left)?;
                let (b, bw, bh) = image(right)?;
                let caption = format!("{left}: {aw}x{ah} | {right}: {bw}x{bh}");
                if columns() < 36 || !super::supports_images() {
                    outln!(
                        "L: {left}  {} bytes\nPNG {aw}x{ah}\nR: {right}  {} bytes\nPNG {bw}x{bh}\n[text only]",
                        a.len(),
                        b.len()
                    )?;
                } else {
                    let mut pixels = vec![0u8; 2 * W * H * 4];
                    tile(a, &mut pixels, 0)?;
                    tile(b, &mut pixels, W)?;
                    let mut sheet = vec![];
                    {
                        let mut encoder = png::Encoder::new(&mut sheet, (W * 2) as u32, H as u32);
                        encoder.set_compression(png::Compression::Best);
                        encoder.set_color(ColorType::Rgba);
                        encoder.set_depth(BitDepth::Eight);
                        encoder
                            .write_header()
                            .map_err(|_| INVALID)?
                            .write_image_data(&pixels)
                            .map_err(|_| INVALID)?;
                    }
                    outln!("PNG {caption}")?;
                    if !super::draw(&sheet, (W * 2) as u32, H as u32, 200)? {
                        outln!("[text only]")?;
                    }
                }
            }
            _ => return Err(USAGE.into()),
        }
        Ok(())
    }
}

fn tile(data: &[u8], pixels: &mut [u8], offset: usize) -> Result<(), String> {
    let mut decoder = png::Decoder::new(data);
    decoder.set_limits(png::Limits {
        bytes: 16 * 1024 * 1024,
    });
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|_| INVALID)?;
    if reader.output_buffer_size() > 16 * 1024 * 1024 {
        return Err("view: 展開後の画像は 16 MiB までです".into());
    }
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).map_err(|_| INVALID)?;
    let (w, h) = (info.width as usize, info.height as usize);
    if w == 0 || h == 0 || info.bit_depth != BitDepth::Eight {
        return Err(INVALID.into());
    }
    let tw = W.min((w * H / h).max(1));
    let th = H.min((h * W / w).max(1));
    let channels = info.color_type.samples();
    for y in 0..th {
        for x in 0..tw {
            let i = ((y * h / th) * w + x * w / tw) * channels;
            let rgba = match &buffer[i..i + channels] {
                [r, g, b, a] => [*r, *g, *b, *a],
                [r, g, b] => [*r, *g, *b, 255],
                [v, a] => [*v, *v, *v, *a],
                [v] => [*v, *v, *v, 255],
                _ => return Err(INVALID.into()),
            };
            let j = ((y + (H - th) / 2) * 2 * W + offset + (W - tw) / 2 + x) * 4;
            pixels[j..j + 4].copy_from_slice(&rgba);
        }
    }
    Ok(())
}
