//! Pictures in files: screenshots are saved as BMP, and the Files app shows BMP
//! and JPEG files.

use alloc::vec::Vec;

use crate::canvas::Canvas;

/// A decoded picture: width, height and 0x00RRGGBB pixels.
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

pub fn is_picture(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".jpg") || n.ends_with(".jpeg") || n.ends_with(".bmp")
}

pub fn decode(name: &str, data: &[u8]) -> Option<Picture> {
    if name.to_ascii_lowercase().ends_with(".bmp") {
        decode_bmp(data)
    } else {
        decode_jpeg(data)
    }
}

fn decode_jpeg(data: &[u8]) -> Option<Picture> {
    let mut dec = zune_jpeg::JpegDecoder::new(data);
    let rgb = dec.decode().ok()?;
    let (w, h) = dec.dimensions()?;
    let px = rgb.chunks_exact(3).map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect();
    Some(Picture { w, h, px })
}

fn le32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

/// Uncompressed 24-bit BMP, bottom-up or top-down.
fn decode_bmp(d: &[u8]) -> Option<Picture> {
    if d.get(0..2)? != b"BM" || *d.get(28)? != 24 {
        return None;
    }
    let off = le32(d, 10)? as usize;
    let w = le32(d, 18)? as usize;
    let raw_h = le32(d, 22)? as i32;
    let (h, flip) = if raw_h < 0 { ((-raw_h) as usize, false) } else { (raw_h as usize, true) };
    let stride = (w * 3).div_ceil(4) * 4;
    if w == 0 || h == 0 || d.len() < off + stride * h {
        return None;
    }
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = if flip { h - 1 - y } else { y };
        let r = &d[off + row * stride..];
        for x in 0..w {
            let (b, g, rr) = (r[x * 3] as u32, r[x * 3 + 1] as u32, r[x * 3 + 2] as u32);
            px.push(rr << 16 | g << 8 | b);
        }
    }
    Some(Picture { w, h, px })
}

/// Saves a canvas as a 24-bit BMP, shrunk by `div` (1 = full size).
pub fn encode_bmp(c: &Canvas, div: usize) -> Vec<u8> {
    let (w, h) = (c.w / div, c.h / div);
    let stride = (w * 3).div_ceil(4) * 4;
    let size = 54 + stride * h;
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(b"BM");
    for v in [size as u32, 0, 54, 40, w as u32, h as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    for v in [0u32, (stride * h) as u32, 2835, 2835, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for y in (0..h).rev() {
        for x in 0..w {
            // average the div x div block
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            for dy in 0..div {
                for dx in 0..div {
                    let p = c.px[(y * div + dy) * c.w + x * div + dx];
                    r += p >> 16 & 0xff;
                    g += p >> 8 & 0xff;
                    b += p & 0xff;
                }
            }
            let n = (div * div) as u32;
            out.extend_from_slice(&[(b / n) as u8, (g / n) as u8, (r / n) as u8]);
        }
        out.resize(out.len() + stride - w * 3, 0);
    }
    out
}

/// Draws the picture into a w x h canvas, keeping its shape, centred on `bg`.
pub fn fit(p: &Picture, w: usize, h: usize, bg: u32) -> Canvas {
    let mut c = Canvas::new(w, h, crate::canvas::unpack(bg));
    if p.w == 0 || p.h == 0 || w == 0 || h == 0 {
        return c;
    }
    // scale so the whole picture fits
    let (sw, sh) = if p.w * h > p.h * w { (w, (p.h * w / p.w).max(1)) } else { ((p.w * h / p.h).max(1), h) };
    let (ox, oy) = ((w - sw) / 2, (h - sh) / 2);
    for y in 0..sh {
        let sy = y * p.h / sh;
        for x in 0..sw {
            c.px[(oy + y) * w + ox + x] = p.px[sy * p.w + x * p.w / sw];
        }
    }
    c
}
