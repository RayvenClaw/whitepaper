//! Unpacks ZIP archives (stored or deflated entries, ZIP64 included) into a directory, for imports.
//! The archive is untrusted: names that would leave the directory, encrypted entries, and entries whose size or
//! checksum differs from what the archive says are errors.
use anyhow::{Context, Result, bail, ensure};
use flate2::{CrcReader, read::DeflateDecoder};
use std::{
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::{Component, Path},
};

const EOCD: u32 = 0x0605_4b50;
const EOCD64: u32 = 0x0606_4b50;
const EOCD64_LOCATOR: u32 = 0x0706_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;

fn u16le(b: &[u8], o: usize) -> Result<u16> {
    let s = b.get(o..o + 2).context("the ZIP file is damaged")?;
    Ok(u16::from_le_bytes(s.try_into()?))
}
fn u32le(b: &[u8], o: usize) -> Result<u32> {
    let s = b.get(o..o + 4).context("the ZIP file is damaged")?;
    Ok(u32::from_le_bytes(s.try_into()?))
}
fn u64le(b: &[u8], o: usize) -> Result<u64> {
    let s = b.get(o..o + 8).context("the ZIP file is damaged")?;
    Ok(u64::from_le_bytes(s.try_into()?))
}

fn read_at(f: &mut File, pos: u64, len: usize) -> Result<Vec<u8>> {
    let mut b = vec![0; len];
    f.seek(SeekFrom::Start(pos))?;
    f.read_exact(&mut b).context("the ZIP file is incomplete")?;
    Ok(b)
}

pub fn is_zip(path: &Path) -> bool {
    let mut b = [0u8; 4];
    File::open(path)
        .and_then(|mut f| f.read_exact(&mut b))
        .is_ok_and(|()| b == LOCAL.to_le_bytes() || b == EOCD.to_le_bytes())
}

/// A relative path made of plain names only, so that joining it to a directory stays inside.
pub fn is_plain(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('\0')
        && Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Number of entries, and the central directory itself.
fn directory(f: &mut File) -> Result<(u64, Vec<u8>)> {
    let len = f.metadata()?.len();
    let tail_len = len.min(22 + u16::MAX as u64);
    let tail_pos = len - tail_len;
    let tail = read_at(f, tail_pos, tail_len as usize)?;
    // the record is at the very end, followed only by a comment of the length it states
    let at = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| {
            tail[i..i + 4] == EOCD.to_le_bytes()
                && u16le(&tail, i + 20).is_ok_and(|c| i + 22 + c as usize == tail.len())
        })
        .context("this is not a complete ZIP file")?;
    let mut count = u16le(&tail, at + 10)? as u64;
    let mut size = u32le(&tail, at + 12)? as u64;
    let mut offset = u32le(&tail, at + 16)? as u64;
    if (count == u16::MAX as u64 || size == u32::MAX as u64 || offset == u32::MAX as u64)
        && let Some(loc) = (tail_pos + at as u64).checked_sub(20)
    {
        let l = read_at(f, loc, 20)?;
        if u32le(&l, 0)? == EOCD64_LOCATOR {
            let r = read_at(f, u64le(&l, 8)?, 56)?;
            ensure!(u32le(&r, 0)? == EOCD64, "the ZIP file is damaged");
            (count, size, offset) = (u64le(&r, 32)?, u64le(&r, 40)?, u64le(&r, 48)?);
        }
    }
    ensure!(
        offset.checked_add(size).is_some_and(|end| end <= len),
        "the ZIP file is damaged"
    );
    Ok((count, read_at(f, offset, size as usize)?))
}

/// `progress` gets the number of entries done and in total.
pub fn extract(zip: &Path, to: &Path, progress: &dyn Fn(u64, u64)) -> Result<()> {
    let mut f = File::open(zip)?;
    let (count, dir) = directory(&mut f)?;
    let mut p = 0;
    for n in 0..count {
        ensure!(u32le(&dir, p)? == CENTRAL, "the ZIP file is damaged");
        let (flags, method, crc) = (
            u16le(&dir, p + 8)?,
            u16le(&dir, p + 10)?,
            u32le(&dir, p + 16)?,
        );
        let mut comp = u32le(&dir, p + 20)? as u64;
        let mut size = u32le(&dir, p + 24)? as u64;
        let mut offset = u32le(&dir, p + 42)? as u64;
        let (name_len, extra_len, comment_len) = (
            u16le(&dir, p + 28)? as usize,
            u16le(&dir, p + 30)? as usize,
            u16le(&dir, p + 32)? as usize,
        );
        let extra_at = p + 46 + name_len;
        let name = dir
            .get(p + 46..extra_at)
            .context("the ZIP file is damaged")?;
        let name = String::from_utf8_lossy(name).into_owned();
        let extra = dir
            .get(extra_at..extra_at + extra_len)
            .context("the ZIP file is damaged")?;
        // ZIP64: the values that did not fit into 32 bits, in this order
        let mut e = 0;
        while e + 4 <= extra.len() {
            let (id, len) = (u16le(extra, e)?, u16le(extra, e + 2)? as usize);
            if id == 1 {
                let mut q = e + 4;
                for v in [&mut size, &mut comp, &mut offset] {
                    if *v == u32::MAX as u64 {
                        *v = u64le(extra, q)?;
                        q += 8;
                    }
                }
            }
            e += 4 + len;
        }
        p = extra_at + extra_len + comment_len;
        progress(n + 1, count);
        if name.ends_with('/') || name.starts_with("__MACOSX/") {
            continue;
        }
        ensure!(is_plain(&name), "unexpected name in the ZIP file: {name}");
        ensure!(
            flags & 1 == 0,
            "the ZIP file is protected with a password; unpack it and make one without"
        );
        // the local header repeats the name, but its extra field may have another length
        let local = read_at(&mut f, offset, 30)?;
        ensure!(u32le(&local, 0)? == LOCAL, "the ZIP file is damaged");
        let skip = 30 + u16le(&local, 26)? as u64 + u16le(&local, 28)? as u64;
        f.seek(SeekFrom::Start(offset + skip))?;
        let raw = BufReader::with_capacity(1 << 16, Read::by_ref(&mut f).take(comp));
        let body: Box<dyn Read> = match method {
            0 => Box::new(raw),
            8 => Box::new(DeflateDecoder::new(raw)),
            m => bail!("{name}: compression method {m} is not supported; use a normal ZIP file"),
        };
        let dest = to.join(&name);
        if let Some(d) = dest.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut out = File::create(&dest).with_context(|| format!("writing {name}"))?;
        // never write more than announced, whatever the data unpacks to
        let mut body = CrcReader::new(body.take(size.saturating_add(1)));
        let written =
            std::io::copy(&mut body, &mut out).with_context(|| format!("unpacking {name}"))?;
        ensure!(
            written == size && body.crc().sum() == crc,
            "the ZIP file is damaged: {name}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zipw::ZipWriter;

    fn unpack(zip: &[u8]) -> (std::path::PathBuf, Result<()>) {
        let root = std::env::temp_dir().join(format!("wp-unzip-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("out")).unwrap();
        std::fs::write(root.join("a.zip"), zip).unwrap();
        let r = extract(&root.join("a.zip"), &root.join("out"), &|_, _| {});
        (root, r)
    }

    #[test]
    fn unpacks_what_the_writer_makes_and_notices_damage() {
        let big = "Rechnung ".repeat(5000).into_bytes();
        let mut z = ZipWriter::new(Vec::new());
        z.add_file("a/Größe.txt", &big, true).unwrap();
        z.add_file("stored", b"plain bytes", false).unwrap();
        let zip = z.finish().unwrap();
        let (root, r) = unpack(&zip);
        r.unwrap();
        assert_eq!(std::fs::read(root.join("out/a/Größe.txt")).unwrap(), big);
        assert_eq!(
            std::fs::read(root.join("out/stored")).unwrap(),
            b"plain bytes"
        );
        std::fs::remove_dir_all(root).unwrap();

        let mut bad = zip.clone();
        let at = bad.windows(5).position(|w| w == b"plain").unwrap();
        bad[at] = b'X';
        for broken in [&bad[..], &zip[..zip.len() - 5], b"PK\x03\x04", b""] {
            let (root, r) = unpack(broken);
            assert!(r.is_err());
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn stays_inside_the_directory() {
        for name in ["../outside", "/abs", "a/../../b"] {
            let mut z = ZipWriter::new(Vec::new());
            z.add_file(name, b"x", false).unwrap();
            let (root, r) = unpack(&z.finish().unwrap());
            assert!(r.unwrap_err().to_string().contains("unexpected name"));
            assert!(!root.join("outside").exists());
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}
