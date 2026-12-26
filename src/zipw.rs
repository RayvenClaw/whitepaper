//! Minimal ZIP writer (stored or deflated entries, UTF-8 names) for downloads. What does not fit into the 32 bits of the
//! classic format, large files and archives, is written as ZIP64.
use anyhow::{Context, Result, ensure};
use flate2::{Compression, Crc, write::DeflateEncoder};
use std::{fs::File, io::Read, io::Write, path::Path};

struct Entry {
    name: Vec<u8>,
    method: u16,
    crc: u32,
    comp: u64,
    size: u64,
    offset: u64,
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

/// A number that says "see the ZIP64 field" if it is too large for its place.
fn short(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The extra field with those of `all` that did not fit into 32 bits; empty if all did.
fn zip64(all: &[u64]) -> Vec<u8> {
    let large: Vec<u8> = all
        .iter()
        .filter(|n| **n >= u32::MAX as u64)
        .flat_map(|n| n.to_le_bytes())
        .collect();
    if large.is_empty() {
        return large;
    }
    let mut x = 1u16.to_le_bytes().to_vec();
    x.extend((large.len() as u16).to_le_bytes());
    x.extend(large);
    x
}

/// The lowest version of the format that can read it.
fn version(extra: &[u8]) -> [u8; 2] {
    (if extra.is_empty() { 20u16 } else { 45 }).to_le_bytes()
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

    /// The header of the next entry; its `comp` bytes have to follow.
    fn begin(&mut self, name: &str, method: u16, crc: u32, comp: u64, size: u64) -> Result<()> {
        let e = Entry {
            name: name.as_bytes().to_vec(),
            method,
            crc,
            comp,
            size,
            offset: self.written,
        };
        // here the format wants both or none
        let extra = match comp.max(size) >= u32::MAX as u64 {
            true => [&[1, 0, 16, 0][..], &size.to_le_bytes(), &comp.to_le_bytes()].concat(),
            false => vec![],
        };
        let shown = |n: u64| if extra.is_empty() { n as u32 } else { u32::MAX };
        let mut h = Vec::with_capacity(30 + e.name.len() + extra.len());
        h.extend(0x0403_4b50u32.to_le_bytes()); // local file header
        h.extend(version(&extra));
        h.extend(0x0800u16.to_le_bytes()); // flags: names are UTF-8
        h.extend(method.to_le_bytes());
        h.extend(self.dos_time.to_le_bytes());
        h.extend(self.dos_date.to_le_bytes());
        h.extend(crc.to_le_bytes());
        h.extend(shown(comp).to_le_bytes());
        h.extend(shown(size).to_le_bytes());
        h.extend((e.name.len() as u16).to_le_bytes());
        h.extend((extra.len() as u16).to_le_bytes());
        h.extend(&e.name);
        h.extend(extra);
        self.put(&h)?;
        self.entries.push(e);
        Ok(())
    }

    /// Add one file. Deflate is used only when it actually makes the entry smaller.
    pub fn add_file(&mut self, name: &str, data: &[u8], deflate: bool) -> Result<()> {
        let mut crc = Crc::new();
        crc.update(data);
        let packed = match deflate {
            true => {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(data)?;
                Some(enc.finish()?).filter(|p| p.len() < data.len())
            }
            false => None,
        };
        let (method, body) = match &packed {
            Some(p) => (8, p.as_slice()),
            None => (0, data),
        };
        self.begin(
            name,
            method,
            crc.sum(),
            body.len() as u64,
            data.len() as u64,
        )?;
        self.put(body)
    }

    /// Add a file from the disk as it is, without reading it into memory as a whole. Its checksum has to stand before it, so
    /// it is read twice.
    pub fn add_path(&mut self, name: &str, path: &Path) -> Result<()> {
        let mut f = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mut buf = vec![0u8; 1 << 16];
        let (mut crc, mut size) = (Crc::new(), 0u64);
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            crc.update(&buf[..n]);
            size += n as u64;
        }
        self.begin(name, 0, crc.sum(), size, size)?;
        // the same open file: one that is replaced meanwhile is still the old one here
        std::io::Seek::rewind(&mut f)?;
        let mut left = size;
        while left > 0 {
            let most = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            let n = f.read(&mut buf[..most])?;
            ensure!(n > 0, "{} became shorter while it was read", path.display());
            self.put(&buf[..n])?;
            left -= n as u64;
        }
        Ok(())
    }

    /// Write the central directory and return the underlying writer.
    pub fn finish(mut self) -> Result<W> {
        let start = self.written;
        let entries = std::mem::take(&mut self.entries);
        for e in &entries {
            let extra = zip64(&[e.size, e.comp, e.offset]);
            let mut h = Vec::with_capacity(46 + e.name.len() + extra.len());
            h.extend(0x0201_4b50u32.to_le_bytes()); // central directory header
            h.extend(0x031eu16.to_le_bytes()); // made by: unix, spec 3.0
            h.extend(version(&extra));
            h.extend(0x0800u16.to_le_bytes());
            h.extend(e.method.to_le_bytes());
            h.extend(self.dos_time.to_le_bytes());
            h.extend(self.dos_date.to_le_bytes());
            h.extend(e.crc.to_le_bytes());
            h.extend(short(e.comp).to_le_bytes());
            h.extend(short(e.size).to_le_bytes());
            h.extend((e.name.len() as u16).to_le_bytes());
            h.extend((extra.len() as u16).to_le_bytes());
            h.extend([0u8; 6]); // comment length, disk number, internal attributes
            h.extend((0o100644u32 << 16).to_le_bytes()); // external attributes: regular file 0644
            h.extend(short(e.offset).to_le_bytes());
            h.extend(&e.name);
            h.extend(extra);
            self.put(&h)?;
        }
        let (n, size) = (entries.len() as u64, self.written - start);
        let mut h = vec![];
        if n >= u16::MAX as u64 || size.max(start) >= u32::MAX as u64 {
            let at = self.written;
            h.extend(0x0606_4b50u32.to_le_bytes()); // end of central directory, ZIP64
            h.extend(44u64.to_le_bytes()); // bytes that follow
            h.extend(0x031eu16.to_le_bytes());
            h.extend(45u16.to_le_bytes());
            h.extend([0u8; 8]); // disk numbers
            for v in [n, n, size, start] {
                h.extend(v.to_le_bytes());
            }
            h.extend(0x0706_4b50u32.to_le_bytes()); // where that record is
            h.extend([0u8; 4]);
            h.extend(at.to_le_bytes());
            h.extend(1u32.to_le_bytes()); // number of disks
        }
        let few = u16::try_from(n).unwrap_or(u16::MAX);
        h.extend(0x0605_4b50u32.to_le_bytes());
        h.extend([0u8; 4]); // disk numbers
        h.extend(few.to_le_bytes());
        h.extend(few.to_le_bytes());
        h.extend(short(size).to_le_bytes());
        h.extend(short(start).to_le_bytes());
        h.extend(0u16.to_le_bytes()); // comment length
        self.put(&h)?;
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

    /// What an unpacking tool other than our own makes of it is tested with `unzip`; this is about the numbers.
    #[test]
    fn large_archives_are_zip64() {
        use crate::unzip;
        use std::io::{Seek, SeekFrom};
        let dir = std::env::temp_dir().join(format!("wp-zip64-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("out")).unwrap();
        let (zip, doc) = (dir.join("a.zip"), dir.join("doc.pdf"));
        let content: Vec<u8> = (0..200_000u32).flat_map(u32::to_le_bytes).collect();
        std::fs::write(&doc, &content).unwrap();
        // as if 5 GB had been written before; a hole in the file takes no space
        let before = 5u64 << 30;
        let mut f = File::create(&zip).unwrap();
        f.seek(SeekFrom::Start(before)).unwrap();
        let mut z = ZipWriter::new(f);
        z.written = before;
        z.add_file("small.txt", b"small", true).unwrap();
        z.add_path("a/doc.pdf", &doc).unwrap();
        z.finish().unwrap();
        unzip::extract(&zip, &dir.join("out"), &|_, _| {}).unwrap();
        assert_eq!(std::fs::read(dir.join("out/small.txt")).unwrap(), b"small");
        assert_eq!(std::fs::read(dir.join("out/a/doc.pdf")).unwrap(), content);

        // more entries than 16 bits can count
        let mut z = ZipWriter::new(std::io::BufWriter::new(File::create(&zip).unwrap()));
        for i in 0..66_000 {
            z.add_file(&format!("f/{i}/"), b"", false).unwrap();
        }
        z.finish().unwrap();
        let seen = std::cell::Cell::new(0);
        unzip::extract(&zip, &dir.join("out"), &|_, n| seen.set(n)).unwrap();
        assert_eq!(seen.get(), 66_000);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
