use std::fs;
use std::path::Path;

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 64);
    out.push(0x78);
    out.push(0x01);
    let mut pos = 0;
    while pos < data.len() {
        let len = (data.len() - pos).min(65535);
        let bfinal = if pos + len == data.len() { 1u8 } else { 0u8 };
        out.push(bfinal);
        let l16 = len as u16;
        out.extend_from_slice(&l16.to_le_bytes());
        out.extend_from_slice(&(!l16).to_le_bytes());
        out.extend_from_slice(&data[pos..pos + len]);
        pos += len;
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn make_rgba_icon(size: u32) -> Vec<u8> {
    let sz = size as f32;
    let r = sz * 0.22;
    let half = sz / 2.0;
    let poly: [(f32, f32); 6] = [
        (13.0, 2.0),
        (4.5, 13.5),
        (11.5, 13.5),
        (10.5, 22.0),
        (19.5, 10.5),
        (12.5, 10.5),
    ];
    let mut pixels = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 + 0.5 - half).abs() - (half - r);
            let dy = (y as f32 + 0.5 - half).abs() - (half - r);
            let dist = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - r;
            let idx = ((y * size + x) * 4) as usize;
            if dist <= 0.5 {
                let alpha = if dist <= -0.5 {
                    255u8
                } else {
                    ((0.5 - dist) * 255.0).clamp(0.0, 255.0) as u8
                };
                let nx = (x as f32 + 0.5) / sz * 24.0;
                let ny = (y as f32 + 0.5) / sz * 24.0;
                let mut inside = false;
                let mut j = poly.len() - 1;
                for i in 0..poly.len() {
                    let (xi, yi) = poly[i];
                    let (xj, yj) = poly[j];
                    if ((yi > ny) != (yj > ny))
                        && (nx < (xj - xi) * (ny - yi) / (yj - yi) + xi)
                    {
                        inside = !inside;
                    }
                    j = i;
                }
                if inside {
                    pixels[idx..idx + 4].copy_from_slice(&[24, 17, 4, alpha]);
                } else {
                    pixels[idx..idx + 4].copy_from_slice(&[245, 158, 11, alpha]);
                }
            }
        }
    }
    pixels
}

fn encode_png_stored(size: u32, rgba: &[u8]) -> Vec<u8> {
    let chunk = |ctype: &[u8; 4], data: &[u8]| -> Vec<u8> {
        let mut c = Vec::with_capacity(4 + data.len());
        c.extend_from_slice(ctype);
        c.extend_from_slice(data);
        let mut out = Vec::with_capacity(12 + data.len());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc32(&c).to_be_bytes());
        out
    };
    let stride = (size * 4) as usize;
    let mut raw = Vec::with_capacity((stride + 1) * size as usize);
    for y in 0..size as usize {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&size.to_be_bytes());
    ihdr.extend_from_slice(&size.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    png.extend_from_slice(&chunk(b"IHDR", &ihdr));
    png.extend_from_slice(&chunk(b"IDAT", &zlib_stored(&raw)));
    png.extend_from_slice(&chunk(b"IEND", &[]));
    png
}

fn encode_ico(png_256: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(22 + png_256.len());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&(png_256.len() as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(png_256);
    out
}

fn ensure_icons() {
    let icons_dir = Path::new("icons");
    let required = ["32x32.png", "128x128.png", "128x128@2x.png", "icon.png", "icon.ico"];
    if required.iter().all(|f| icons_dir.join(f).exists()) {
        return;
    }
    let _ = fs::create_dir_all(icons_dir);
    let p32 = encode_png_stored(32, &make_rgba_icon(32));
    let p128 = encode_png_stored(128, &make_rgba_icon(128));
    let p256 = encode_png_stored(256, &make_rgba_icon(256));
    let _ = fs::write(icons_dir.join("32x32.png"), &p32);
    let _ = fs::write(icons_dir.join("128x128.png"), &p128);
    let _ = fs::write(icons_dir.join("128x128@2x.png"), &p256);
    let _ = fs::write(icons_dir.join("icon.png"), &p256);
    let _ = fs::write(icons_dir.join("icon.ico"), encode_ico(&p256));
}

fn main() {
    ensure_icons();
    tauri_build::build();
}
