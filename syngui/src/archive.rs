//! Чтение архивов без внешних утилит: zip (методы stored и deflate) и потоки zlib.
//!
//! ```ignore
//! let zip = syngui::archive::ZipArchive::open("project.drp")?;
//! for name in zip.names() { … }
//! let xml = zip.read("project.xml")?;
//! let raw = syngui::archive::zlib_decompress(&bytes)?;
//! ```

use std::io;
use std::path::Path;

/// Запись каталога zip.
#[derive(Clone, Debug)]
pub struct ZipEntry {
    pub name: String,
    /// 0 — без сжатия, 8 — deflate.
    pub method: u16,
    pub compressed_size: u64,
    pub size: u64,
    /// Смещение локального заголовка.
    offset: u64,
}

/// Архив zip, целиком в памяти.
pub struct ZipArchive {
    data: Vec<u8>,
    entries: Vec<ZipEntry>,
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

fn u16_at(d: &[u8], i: usize) -> io::Result<u16> {
    d.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| bad("zip: обрыв данных"))
}

fn u32_at(d: &[u8], i: usize) -> io::Result<u32> {
    d.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| bad("zip: обрыв данных"))
}

fn u64_at(d: &[u8], i: usize) -> io::Result<u64> {
    d.get(i..i + 8)
        .map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
        .ok_or_else(|| bad("zip: обрыв данных"))
}

impl ZipArchive {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::from_bytes(std::fs::read(path)?)
    }

    pub fn from_bytes(data: Vec<u8>) -> io::Result<Self> {
        // конец центрального каталога: сигнатура 0x06054b50 в последних 64 КБ
        let lo = data.len().saturating_sub(65_557);
        let eocd = (lo..data.len().saturating_sub(21))
            .rev()
            .find(|&i| data[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
            .ok_or_else(|| bad("zip: нет конца каталога"))?;
        let mut count = u16_at(&data, eocd + 10)? as u64;
        let mut cd_off = u32_at(&data, eocd + 16)? as u64;
        // zip64: локатор перед EOCD
        if eocd >= 20 && data[eocd - 20..eocd - 16] == [0x50, 0x4b, 0x06, 0x07] {
            let z64 = u64_at(&data, eocd - 12)? as usize;
            if data.get(z64..z64 + 4) == Some(&[0x50, 0x4b, 0x06, 0x06]) {
                count = u64_at(&data, z64 + 32)?;
                cd_off = u64_at(&data, z64 + 48)?;
            }
        }
        let mut entries = Vec::with_capacity(count as usize);
        let mut p = cd_off as usize;
        for _ in 0..count {
            if u32_at(&data, p)? != 0x0201_4b50 {
                return Err(bad("zip: испорчен каталог"));
            }
            let method = u16_at(&data, p + 10)?;
            let mut csize = u32_at(&data, p + 20)? as u64;
            let mut size = u32_at(&data, p + 24)? as u64;
            let nlen = u16_at(&data, p + 28)? as usize;
            let xlen = u16_at(&data, p + 30)? as usize;
            let clen = u16_at(&data, p + 32)? as usize;
            let mut offset = u32_at(&data, p + 42)? as u64;
            let name_b = data.get(p + 46..p + 46 + nlen).ok_or_else(|| bad("zip: обрыв имени"))?;
            let name = String::from_utf8_lossy(name_b).into_owned();
            // дополнительное поле zip64 (0x0001): размеры и смещение, если в каталоге 0xFFFFFFFF
            let mut x = p + 46 + nlen;
            let xend = x + xlen;
            while x + 4 <= xend {
                let id = u16_at(&data, x)?;
                let len = u16_at(&data, x + 2)? as usize;
                if id == 1 {
                    let mut q = x + 4;
                    if size == 0xFFFF_FFFF {
                        size = u64_at(&data, q)?;
                        q += 8;
                    }
                    if csize == 0xFFFF_FFFF {
                        csize = u64_at(&data, q)?;
                        q += 8;
                    }
                    if offset == 0xFFFF_FFFF {
                        offset = u64_at(&data, q)?;
                    }
                }
                x += 4 + len;
            }
            entries.push(ZipEntry { name, method, compressed_size: csize, size, offset });
            p += 46 + nlen + xlen + clen;
        }
        Ok(Self { data, entries })
    }

    pub fn entries(&self) -> &[ZipEntry] {
        &self.entries
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.name.as_str())
    }

    /// Содержимое записи по точному имени.
    pub fn read(&self, name: &str) -> io::Result<Vec<u8>> {
        let e = self
            .entries
            .iter()
            .find(|e| e.name == name)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("zip: нет {name}")))?;
        self.read_entry(e)
    }

    pub fn read_entry(&self, e: &ZipEntry) -> io::Result<Vec<u8>> {
        let p = e.offset as usize;
        if u32_at(&self.data, p)? != 0x0403_4b50 {
            return Err(bad("zip: испорчен локальный заголовок"));
        }
        let nlen = u16_at(&self.data, p + 26)? as usize;
        let xlen = u16_at(&self.data, p + 28)? as usize;
        let start = p + 30 + nlen + xlen;
        let raw = self
            .data
            .get(start..start + e.compressed_size as usize)
            .ok_or_else(|| bad("zip: обрыв данных записи"))?;
        match e.method {
            0 => Ok(raw.to_vec()),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(raw, (e.size as usize).max(1) * 2 + 1024)
                .map_err(|err| bad(&format!("zip: deflate: {err:?}"))),
            m => Err(bad(&format!("zip: метод сжатия {m} не поддерживается"))),
        }
    }
}

/// Распаковать поток zlib (заголовок 0x78 …).
pub fn zlib_decompress(data: &[u8]) -> io::Result<Vec<u8>> {
    miniz_oxide::inflate::decompress_to_vec_zlib(data).map_err(|err| bad(&format!("zlib: {err:?}")))
}

/// Распаковать «сырой» deflate без заголовка.
pub fn inflate(data: &[u8]) -> io::Result<Vec<u8>> {
    miniz_oxide::inflate::decompress_to_vec(data).map_err(|err| bad(&format!("deflate: {err:?}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zlib_roundtrip() {
        let src = b"Composition { Tools = ordered() { } }".repeat(50);
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&src, 6);
        assert_eq!(zlib_decompress(&z).unwrap(), src);
    }

    /// Собрать zip из двух записей (stored и deflate) и прочитать обратно.
    #[test]
    fn zip_stored_and_deflate() {
        fn crc32(d: &[u8]) -> u32 {
            let mut c = 0xFFFF_FFFFu32;
            for &b in d {
                c ^= b as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
                }
            }
            !c
        }
        let files: [(&str, Vec<u8>, u16); 2] = [("a.txt", b"hello".to_vec(), 0), ("dir/b.xml", b"<x>".repeat(100), 8)];
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, body, method) in &files {
            let comp = if *method == 8 { miniz_oxide::deflate::compress_to_vec(body, 6) } else { body.clone() };
            let off = out.len() as u32;
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0]);
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0, 0, 0, 0]);
            out.extend_from_slice(&crc32(body).to_le_bytes());
            out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&comp);
            cd.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0]);
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&[0, 0, 0, 0]);
            cd.extend_from_slice(&crc32(body).to_le_bytes());
            cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(body.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&[0; 12]);
            cd.extend_from_slice(&off.to_le_bytes());
            cd.extend_from_slice(name.as_bytes());
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0, 2, 0, 2, 0]);
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        let z = ZipArchive::from_bytes(out).unwrap();
        assert_eq!(z.names().collect::<Vec<_>>(), ["a.txt", "dir/b.xml"]);
        assert_eq!(z.read("a.txt").unwrap(), b"hello");
        assert_eq!(z.read("dir/b.xml").unwrap(), b"<x>".repeat(100));
    }
}
