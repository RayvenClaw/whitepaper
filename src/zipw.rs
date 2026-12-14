//! Minimal ZIP writer (stored or deflated entries, UTF-8 names) for bulk download.
//! Limits of the classic format apply (no ZIP64): at most 65 535 entries and 4 GiB per archive.
use anyhow::{Result, bail};
use flate2::{Compression, Crc, write::DeflateEncoder};
use std::io::Write;

struct Entry {
    name: Vec<u8>,
    method: u16,
    crc: u32,
    comp: u32,
    size: u32,
    offset: u32,
}

pub struct ZipWriter<W: Write> {
    out: W,
    written: u64,
    entries: Vec<Entry>,
    dos_time: u16,
    dos_date: u16,
}

/// MS-DOS time and date fields for `now` (UTC), as the ZIP format wants them.
fn dos_datetime(t: chrono::DateTime<chrono::Utc>) -> (u16, u16) {
    use chrono::{Datelike, Timelike};
    let year = (t.year().clamp(1980, 2107) - 1980) as u16;
    let date = (year << 9) | ((t.month() as u16) << 5) | t.day() as u16;
    let time = ((t.hour() as u16) << 11) | ((t.minute() as u16) << 5) | (t.second() as u16 / 2);
    (time, date)
}

impl<W: Write> ZipWriter<W> {
    pub fn new(out: W) -> Self {
        let (dos_time, dos_date) = dos_datetime(chrono::Utc::now());
        Self {
            out,
            written: 0,
            entries: vec![],
            dos_time,
            dos_date,
        }
    }

    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        self.out.write_all(bytes)?;
        self.written += bytes.len() as u64;
        Ok(())
    }

    /// Add one file. Deflate is used only when it actually makes the entry smaller.
    pub fn add_file(&mut self, name: &str, data: &[u8], deflate: bool) -> Result<()> {
        if self.entries.len() >= u16::MAX as usize {
            bail!("too many files for a ZIP archive (limit 65535)");
        }
        if data.len() as u64 >= u32::MAX as u64
            || self.written + data.len() as u64 >= u32::MAX as u64 - 1_000_000
        {
            bail!("the selection is larger than 4 GiB; download fewer documents at once");
        }
        let mut crc = Crc::new();
        crc.update(data);
        let (method, body): (u16, std::borrow::Cow<[u8]>) = if deflate {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data)?;
            let packed = enc.finish()?;
            if packed.len() < data.len() {
                (8, packed.into())
            } else {
                (0, data.into())
            }
        } else {
            (0, data.into())
        };
        let name_bytes = name.as_bytes().to_vec();
        let offset = self.written as u32;
        let mut h = Vec::with_capacity(30 + name_bytes.len());
        h.extend_from_slice(&0x0403_4b50u32.to_le_bytes()); // local file header
        h.extend_from_slice(&20u16.to_le_bytes()); // version needed
        h.extend_from_slice(&0x0800u16.to_le_bytes()); // flags: names are UTF-8
        h.extend_from_slice(&method.to_le_bytes());
        h.extend_from_slice(&self.dos_time.to_le_bytes());
        h.extend_from_slice(&self.dos_date.to_le_bytes());
        h.extend_from_slice(&crc.sum().to_le_bytes());
        h.extend_from_slice(&(body.len() as u32).to_le_bytes());
        h.extend_from_slice(&(data.len() as u32).to_le_bytes());
        h.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes()); // extra length
        h.extend_from_slice(&name_bytes);
        self.put(&h)?;
        self.put(&body)?;
        self.entries.push(Entry {
            name: name_bytes,
            method,
            crc: crc.sum(),
            comp: body.len() as u32,
            size: data.len() as u32,
            offset,
        });
        Ok(())
    }

    /// Write the central directory and return the underlying writer.
    pub fn finish(mut self) -> Result<W> {
        let cd_start = self.written as u32;
        let entries = std::mem::take(&mut self.entries);
        for e in &entries {
            let mut h = Vec::with_capacity(46 + e.name.len());
            h.extend_from_slice(&0x0201_4b50u32.to_le_bytes()); // central directory header
            h.extend_from_slice(&0x031eu16.to_le_bytes()); // made by: unix, spec 3.0
            h.extend_from_slice(&20u16.to_le_bytes());
            h.extend_from_slice(&0x0800u16.to_le_bytes());
            h.extend_from_slice(&e.method.to_le_bytes());
            h.extend_from_slice(&self.dos_time.to_le_bytes());
            h.extend_from_slice(&self.dos_date.to_le_bytes());
            h.extend_from_slice(&e.crc.to_le_bytes());
            h.extend_from_slice(&e.comp.to_le_bytes());
            h.extend_from_slice(&e.size.to_le_bytes());
            h.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
            h.extend_from_slice(&[0u8; 8]); // extra len, comment len, disk number, internal attrs
            h.extend_from_slice(&(0o100644u32 << 16).to_le_bytes()); // external attrs: regular file 0644
            h.extend_from_slice(&e.offset.to_le_bytes());
            h.extend_from_slice(&e.name);
            self.put(&h)?;
        }
        let cd_size = self.written as u32 - cd_start;
        let mut eocd = Vec::with_capacity(22);
        eocd.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        eocd.extend_from_slice(&[0u8; 4]); // disk numbers
        eocd.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        eocd.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        eocd.extend_from_slice(&cd_size.to_le_bytes());
        eocd.extend_from_slice(&cd_start.to_le_bytes());
        eocd.extend_from_slice(&0u16.to_le_bytes()); // comment length
        self.put(&eocd)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::DeflateDecoder;
    use std::io::Read;

    fn u16le(b: &[u8], o: usize) -> u16 {
        u16::from_le_bytes(b[o..o + 2].try_into().unwrap())
    }
    fn u32le(b: &[u8], o: usize) -> u32 {
        u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
    }

    /// Read the archive back through its central directory, as any unzip tool does.
    fn read_back(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
        let eocd = zip.len() - 22;
        assert_eq!(u32le(zip, eocd), 0x0605_4b50);
        let n = u16le(zip, eocd + 10) as usize;
        let mut pos = u32le(zip, eocd + 16) as usize;
        let mut out = vec![];
        for _ in 0..n {
            assert_eq!(u32le(zip, pos), 0x0201_4b50);
            let (method, crc, comp, size) = (
                u16le(zip, pos + 10),
                u32le(zip, pos + 16),
                u32le(zip, pos + 20) as usize,
                u32le(zip, pos + 24) as usize,
            );
            let (nlen, off) = (u16le(zip, pos + 28) as usize, u32le(zip, pos + 42) as usize);
            let name = String::from_utf8(zip[pos + 46..pos + 46 + nlen].to_vec()).unwrap();
            assert_eq!(u32le(zip, off), 0x0403_4b50);
            let data_start =
                off + 30 + u16le(zip, off + 26) as usize + u16le(zip, off + 28) as usize;
            let raw = &zip[data_start..data_start + comp];
            let mut data = vec![];
            if method == 8 {
                DeflateDecoder::new(raw).read_to_end(&mut data).unwrap();
            } else {
                data = raw.to_vec();
            }
            assert_eq!(data.len(), size);
            let mut c = Crc::new();
            c.update(&data);
            assert_eq!(c.sum(), crc, "crc of {name}");
            out.push((name, data));
            pos += 46 + nlen;
        }
        out
    }

    #[test]
    fn stored_and_deflated_entries_round_trip() {
        let mut z = ZipWriter::new(Vec::new());
        let big = "Rechnung Größe äöü ".repeat(500).into_bytes();
        z.add_file("a/rechnung.pdf", &big, true).unwrap();
        z.add_file("Ünïcode name.txt", b"tiny", true).unwrap(); // too small to compress: stored
        z.add_file("empty", b"", false).unwrap();
        let bytes = z.finish().unwrap();
        let files = read_back(&bytes);
        assert_eq!(
            files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
            ["a/rechnung.pdf", "Ünïcode name.txt", "empty"]
        );
        assert_eq!(files[0].1, big);
        assert_eq!(files[1].1, b"tiny");
        assert!(files[2].1.is_empty());
        assert!(bytes.len() < big.len(), "the repetitive entry was deflated");
    }
}
