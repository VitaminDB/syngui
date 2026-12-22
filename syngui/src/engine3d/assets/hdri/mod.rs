use std::f32::consts::PI;

#[derive(Clone, Debug)]
pub struct HdriImage {
    pub width: u32,
    pub height: u32,
    pub rgba_f32: Vec<[f32; 4]>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct EnvAliasEntry {
    pub prob: f32,
    pub alias: u32,
    pub pdf: f32,
    pub _pad: u32,
}

pub fn load_hdr_bytes(bytes: &[u8]) -> Result<HdriImage, String> {
    let mut pos = 0usize;
    let mut width = 0usize;
    let mut height = 0usize;
    while pos < bytes.len() {
        let start = pos;
        while pos < bytes.len() && bytes[pos] != b'\n' {
            pos += 1;
        }
        let line = std::str::from_utf8(&bytes[start..pos]).unwrap_or("").trim();
        pos += 1;
        if line.is_empty() {
            let r_start = pos;
            while pos < bytes.len() && bytes[pos] != b'\n' {
                pos += 1;
            }
            let res_line = std::str::from_utf8(&bytes[r_start..pos]).unwrap_or("").trim();
            pos += 1;
            let parts: Vec<&str> = res_line.split_whitespace().collect();
            if parts.len() >= 4 {
                height = parts[1].parse().unwrap_or(0);
                width = parts[3].parse().unwrap_or(0);
            }
            break;
        }
    }
    if width == 0 || height == 0 {
        return Err("invalid Radiance HDR resolution".into());
    }

    let mut rgba_f32 = vec![[0.0f32; 4]; width * height];
    let mut scanline = vec![0u8; width * 4];
    for y in 0..height {
        if pos + 4 > bytes.len() {
            break;
        }
        let is_new_rle = bytes[pos] == 2
            && bytes[pos + 1] == 2
            && ((bytes[pos + 2] as usize) << 8 | bytes[pos + 3] as usize) == width;
        if is_new_rle {
            pos += 4;
            for ch in 0..4 {
                let mut x = 0usize;
                while x < width && pos < bytes.len() {
                    let code = bytes[pos];
                    pos += 1;
                    if code > 128 {
                        let count = (code - 128) as usize;
                        let val = *bytes.get(pos).unwrap_or(&0);
                        pos += 1;
                        for _ in 0..count {
                            if x < width {
                                scanline[x * 4 + ch] = val;
                                x += 1;
                            }
                        }
                    } else {
                        let count = code as usize;
                        for _ in 0..count {
                            let val = *bytes.get(pos).unwrap_or(&0);
                            pos += 1;
                            if x < width {
                                scanline[x * 4 + ch] = val;
                                x += 1;
                            }
                        }
                    }
                }
            }
        } else {
            let n = (width * 4).min(bytes.len().saturating_sub(pos));
            scanline[..n].copy_from_slice(&bytes[pos..pos + n]);
            pos += n;
        }
        for x in 0..width {
            let r = scanline[x * 4];
            let g = scanline[x * 4 + 1];
            let b = scanline[x * 4 + 2];
            let e = scanline[x * 4 + 3];
            rgba_f32[y * width + x] = rgbe_to_linear(r, g, b, e);
        }
    }

    Ok(HdriImage {
        width: width as u32,
        height: height as u32,
        rgba_f32,
    })
}

#[inline]
fn rgbe_to_linear(r: u8, g: u8, b: u8, e: u8) -> [f32; 4] {
    if e == 0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let scale = 2.0f32.powi(e as i32 - 128 - 8);
    [
        (r as f32 + 0.5) * scale,
        (g as f32 + 0.5) * scale,
        (b as f32 + 0.5) * scale,
        1.0,
    ]
}

pub fn load_exr_bytes(bytes: &[u8]) -> Result<HdriImage, String> {
    if bytes.len() < 8 || u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) != 20000630 {
        return Err("invalid OpenEXR magic".into());
    }
    let mut pos = 8usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut compression = 0u8;
    let mut channels: Vec<(String, u32)> = Vec::new();

    while pos < bytes.len() && bytes[pos] != 0 {
        let name_end = bytes[pos..].iter().position(|&b| b == 0).ok_or("bad EXR header")?;
        let attr_name = std::str::from_utf8(&bytes[pos..pos + name_end]).unwrap_or("");
        pos += name_end + 1;
        let type_end = bytes[pos..].iter().position(|&b| b == 0).ok_or("bad EXR attr type")?;
        pos += type_end + 1;
        if pos + 4 > bytes.len() {
            return Err("truncated EXR header".into());
        }
        let size = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        pos += 4;
        if pos + size > bytes.len() {
            return Err("truncated EXR attr value".into());
        }
        let val = &bytes[pos..pos + size];
        match attr_name {
            "dataWindow" if size >= 16 => {
                let x0 = i32::from_le_bytes([val[0], val[1], val[2], val[3]]);
                let y0 = i32::from_le_bytes([val[4], val[5], val[6], val[7]]);
                let x1 = i32::from_le_bytes([val[8], val[9], val[10], val[11]]);
                let y1 = i32::from_le_bytes([val[12], val[13], val[14], val[15]]);
                width = (x1 - x0 + 1).max(0) as u32;
                height = (y1 - y0 + 1).max(0) as u32;
            }
            "compression" if size >= 1 => compression = val[0],
            "channels" => {
                let mut cp = 0usize;
                while cp < val.len() && val[cp] != 0 {
                    let Some(ce) = val[cp..].iter().position(|&b| b == 0) else { break };
                    let cname = std::str::from_utf8(&val[cp..cp + ce]).unwrap_or("").to_string();
                    cp += ce + 1;
                    if cp + 16 > val.len() {
                        break;
                    }
                    let ptype = u32::from_le_bytes([val[cp], val[cp + 1], val[cp + 2], val[cp + 3]]);
                    channels.push((cname, ptype));
                    cp += 16;
                }
            }
            _ => {}
        }
        pos += size;
    }
    pos += 1;
    if compression != 0 {
        return Err(format!("compressed EXR (mode {compression}) requires uncompressed EXR"));
    }
    if width == 0 || height == 0 {
        return Err("empty EXR image".into());
    }
    let w = width as usize;
    let h = height as usize;
    let offset_table_bytes = h * 8;
    if pos + offset_table_bytes > bytes.len() {
        return Err("truncated EXR line offset table".into());
    }
    let mut offsets = Vec::with_capacity(h);
    for i in 0..h {
        let o = pos + i * 8;
        offsets.push(u64::from_le_bytes([
            bytes[o],
            bytes[o + 1],
            bytes[o + 2],
            bytes[o + 3],
            bytes[o + 4],
            bytes[o + 5],
            bytes[o + 6],
            bytes[o + 7],
        ]) as usize);
    }

    let mut rgba_f32 = vec![[0.0, 0.0, 0.0, 1.0]; w * h];
    for (row, &off) in offsets.iter().enumerate() {
        if off + 8 > bytes.len() {
            continue;
        }
        let mut p = off + 8;
        for (cname, ptype) in &channels {
            let ch_idx = match cname.as_str() {
                "R" => Some(0),
                "G" => Some(1),
                "B" => Some(2),
                "A" => Some(3),
                _ => None,
            };
            let bpp = if *ptype == 1 { 2 } else { 4 };
            for x in 0..w {
                if p + bpp > bytes.len() {
                    break;
                }
                let val = if *ptype == 1 {
                    f16_to_f32(u16::from_le_bytes([bytes[p], bytes[p + 1]]))
                } else {
                    f32::from_le_bytes([bytes[p], bytes[p + 1], bytes[p + 2], bytes[p + 3]])
                };
                if let Some(ci) = ch_idx {
                    rgba_f32[row * w + x][ci] = val;
                }
                p += bpp;
            }
        }
    }

    Ok(HdriImage {
        width,
        height,
        rgba_f32,
    })
}

fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) as u32) << 31;
    let exp = ((h >> 10) & 0x1F) as u32;
    let frac = (h & 0x03FF) as u32;
    if exp == 0 {
        if frac == 0 {
            f32::from_bits(sign)
        } else {
            let v = (frac as f32) * 2.0f32.powi(-24);
            if sign != 0 { -v } else { v }
        }
    } else if exp == 31 {
        f32::from_bits(sign | 0x7F80_0000 | (frac << 13))
    } else {
        f32::from_bits(sign | ((exp + 112) << 23) | (frac << 13))
    }
}

pub fn build_env_alias_table(img: &HdriImage) -> Vec<EnvAliasEntry> {
    let n = (img.width as usize) * (img.height as usize);
    if n == 0 {
        return Vec::new();
    }
    let mut weights = vec![0.0f64; n];
    let mut total = 0.0f64;
    for y in 0..img.height as usize {
        let theta = ((y as f32 + 0.5) / img.height as f32) * PI;
        let sin_t = theta.sin().max(1e-6) as f64;
        for x in 0..img.width as usize {
            let idx = y * img.width as usize + x;
            let c = img.rgba_f32[idx];
            let lum = (0.2126 * c[0] as f64 + 0.7152 * c[1] as f64 + 0.0722 * c[2] as f64).max(0.0);
            let w = lum * sin_t;
            weights[idx] = w;
            total += w;
        }
    }
    if total <= 1e-12 {
        return vec![
            EnvAliasEntry {
                prob: 1.0,
                alias: 0,
                pdf: 1.0 / n as f32,
                _pad: 0,
            };
            n
        ];
    }

    let mut scaled = vec![0.0f64; n];
    let mut small = Vec::new();
    let mut large = Vec::new();
    for i in 0..n {
        let p = (weights[i] / total) * n as f64;
        scaled[i] = p;
        if p < 1.0 {
            small.push(i);
        } else {
            large.push(i);
        }
    }

    let mut table = vec![EnvAliasEntry::default(); n];
    for i in 0..n {
        table[i].pdf = (weights[i] / total) as f32;
        table[i].alias = i as u32;
        table[i].prob = 1.0;
    }

    while let (Some(l), Some(g)) = (small.pop(), large.pop()) {
        table[l].prob = scaled[l] as f32;
        table[l].alias = g as u32;
        scaled[g] = (scaled[g] + scaled[l]) - 1.0;
        if scaled[g] < 1.0 {
            small.push(g);
        } else {
            large.push(g);
        }
    }
    for i in small.into_iter().chain(large.into_iter()) {
        table[i].prob = 1.0;
        table[i].alias = i as u32;
    }
    table
}
