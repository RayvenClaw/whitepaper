//! Documents as an ordinary ZIP file that any computer opens: everything on the phone, or the
//! emergency folder for relatives.
use crate::{
    Store,
    compose::{self, Look, Memo},
    util,
};
use anyhow::{Result, bail};
use serde_json::json;
use std::{
    collections::HashSet,
    fs::File,
    io::{Read, Write},
    sync::atomic::{AtomicBool, Ordering},
};

const fn table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 == 1 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}
static CRC: [u32; 256] = table();

fn crc(mut c: u32, b: &[u8]) -> u32 {
    for x in b {
        c = CRC[((c ^ *x as u32) & 0xff) as usize] ^ (c >> 8);
    }
    c
}

/// Documents are compressed already, so files are stored as they are. The sums follow the data,
/// so the target needs no seeking: a phone's cloud folder cannot.
struct Zip<W: Write> {
    out: W,
    at: u64,
    central: Vec<u8>,
    files: u16,
    names: HashSet<String>,
    time: [u8; 4],
}

impl<W: Write> Zip<W> {
    fn new(out: W) -> Zip<W> {
        let n = jiff::Zoned::now();
        let time = ((n.hour() as u16) << 11) | ((n.minute() as u16) << 5) | (n.second() as u16 / 2);
        let day =
            (((n.year() - 1980).max(0) as u16) << 9) | ((n.month() as u16) << 5) | n.day() as u16;
        let [a, b] = time.to_le_bytes();
        let [c, d] = day.to_le_bytes();
        Zip {
            out,
            at: 0,
            central: vec![],
            files: 0,
            names: HashSet::new(),
            time: [a, b, c, d],
        }
    }
    fn put(&mut self, b: &[u8]) -> Result<()> {
        self.out.write_all(b)?;
        self.at += b.len() as u64;
        if self.at > u32::MAX as u64 - 100_000_000 {
            bail!("This is too much for a ZIP file. A backup can hold it.");
        }
        Ok(())
    }
    /// Returns the name it got: a second `a.pdf` becomes `a (2).pdf`.
    fn add(&mut self, name: &str, r: &mut dyn Read) -> Result<String> {
        if self.files == u16::MAX {
            bail!("These are too many files for a ZIP file. A backup can hold them.");
        }
        let mut full = name.to_string();
        let (stem, ext) = name
            .rsplit_once('.')
            .map_or((name, String::new()), |(a, b)| (a, format!(".{b}")));
        let mut n = 2;
        // not even in capitals, or Windows overwrites one with the other
        while !self.names.insert(full.to_lowercase()) {
            full = format!("{stem} ({n}){ext}");
            n += 1;
        }
        let at = self.at as u32;
        let len = (full.len() as u16).to_le_bytes();
        // sums follow, names are UTF-8
        let mut head = vec![20, 0, 0x08, 0x08, 0, 0];
        head.extend(self.time);
        self.put(b"PK\x03\x04")?;
        self.put(&head)?;
        self.put(&[0; 12])?;
        self.put(&len)?;
        self.put(&[0; 2])?;
        self.put(full.as_bytes())?;
        let (mut c, mut size) = (u32::MAX, 0u64);
        util::copy_with(r, |b| {
            c = crc(c, b);
            size += b.len() as u64;
            self.put(b)
        })?;
        let mut sums = (!c).to_le_bytes().to_vec();
        sums.extend((size as u32).to_le_bytes());
        sums.extend((size as u32).to_le_bytes());
        self.put(b"PK\x07\x08")?;
        self.put(&sums)?;
        self.central.extend(b"PK\x01\x02\x14\x00");
        self.central.extend(head);
        self.central.extend(sums);
        self.central.extend(len);
        self.central.extend([0; 12]);
        self.central.extend(at.to_le_bytes());
        self.central.extend(full.as_bytes());
        self.files += 1;
        Ok(full)
    }
    fn finish(mut self) -> Result<W> {
        let (at, c) = (self.at as u32, std::mem::take(&mut self.central));
        self.put(&c)?;
        let n = self.files.to_le_bytes();
        self.put(b"PK\x05\x06\0\0\0\0")?;
        self.put(&n)?;
        self.put(&n)?;
        self.put(&(c.len() as u32).to_le_bytes())?;
        self.put(&at.to_le_bytes())?;
        self.put(&[0; 2])?;
        self.out.flush()?;
        Ok(self.out)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exported {
    pub documents: usize,
    /// Titles of those whose file is not on the phone.
    pub missing: Vec<String>,
}

/// Write the documents `ids` and their details. `relatives`: also a first page that lists them and
/// says what the user wrote for those who need it.
pub fn write(
    s: &Store,
    ids: &[i64],
    relatives: Option<&str>,
    out: File,
    stop: &AtomicBool,
) -> Result<Exported> {
    let mut z = Zip::new(std::io::BufWriter::new(out));
    let (mut res, mut list, mut rows) = (Exported::default(), vec![], String::new());
    let names = |kind: &str| -> Result<std::collections::HashMap<i64, String>> {
        Ok(s.entities(kind)?
            .into_iter()
            .map(|e| (e.id, e.name))
            .collect())
    };
    let (tags, who, types) = (
        names("tags")?,
        names("correspondents")?,
        names("document_types")?,
    );
    let dir = if relatives.is_some() {
        ""
    } else {
        "documents/"
    };
    for id in ids {
        if stop.load(Ordering::Relaxed) {
            bail!("Stopped.");
        }
        let Some(d) = s.detail(*id)? else { continue };
        let file = match s.file(*id, "view") {
            Some(p) => {
                let (n, _) = s.outside_name(*id)?;
                res.documents += 1;
                Some(z.add(&format!("{dir}{n}"), &mut File::open(p)?)?)
            }
            None => {
                res.missing.push(d.doc.title.clone());
                None
            }
        };
        let of = |m: &std::collections::HashMap<i64, String>, i: Option<i64>| {
            i.and_then(|i| m.get(&i).cloned())
        };
        let (from, kind) = (
            of(&who, d.doc.correspondent),
            of(&types, d.doc.document_type),
        );
        rows += &format!("- **{}**\n", d.doc.title.replace("**", "* *"));
        let more: Vec<String> = [
            Some(util::nice_date(&d.doc.created)),
            from.clone(),
            kind.clone(),
        ]
        .into_iter()
        .flatten()
        .chain(file.is_none().then(|| "not in this folder".to_string()))
        .collect();
        rows += &format!("    {}\n", more.join(" · "));
        list.push(json!({
            "id": id, "title": d.doc.title, "file": file, "created": d.doc.created, "added": d.doc.added,
            "correspondent": from, "document_type": kind,
            "archive_serial_number": d.doc.asn,
            "tags": d.doc.tags.iter().filter_map(|t| tags.get(t)).collect::<Vec<_>>(),
            "notes": d.notes.iter().map(|n| &n.text).collect::<Vec<_>>(),
            "custom_fields": d.custom_fields.iter().map(|(k, v)| json!({"name": k, "value": v})).collect::<Vec<_>>(),
            "text": d.content,
        }));
    }
    match relatives {
        Some(note) => {
            let pdf = overview(note, &rows, Look::default())?;
            z.add("00 Read this first.pdf", &mut &pdf[..])?;
        }
        None => {
            let v = serde_json::to_vec_pretty(&list)?;
            z.add("documents.json", &mut &v[..])?;
        }
    }
    let f = z.finish()?.into_inner().map_err(|e| e.into_error())?;
    let _ = f.sync_all();
    Ok(res)
}

/// The first page of the emergency folder.
pub fn overview(note: &str, rows: &str, look: Look) -> Result<Vec<u8>> {
    let mut text = String::new();
    if !note.trim().is_empty() {
        text += &format!("{}\n\n", note.trim());
    }
    text += &format!("## Documents\n{rows}");
    compose::memo(&Memo {
        title: "Emergency folder".into(),
        line: format!("As of {}", util::nice_date(&util::today())),
        text,
        look,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{
        put_doc,
        tests::{TempDir, server_doc},
    };

    #[test]
    fn the_sum_is_the_usual_one() {
        assert_eq!(!crc(u32::MAX, b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn a_zip_other_programs_read() {
        let d = TempDir::new();
        let mut s = Store::open(&d.0).unwrap();
        for i in 1..=3 {
            put_doc(&s.db, &server_doc(i, "Same title")).unwrap();
        }
        for i in 1..=2 {
            let p = s.file_path(i, "view");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, format!("file {i}")).unwrap();
            s.put_file(i, "view", None, 6, "r").unwrap();
        }
        let _ = &mut s;
        let to = d.0.join("out.zip");
        let stop = AtomicBool::new(false);
        for note in [None, Some("Call Ann.")] {
            let r = write(&s, &[1, 2, 3], note, File::create(&to).unwrap(), &stop).unwrap();
            assert_eq!((r.documents, r.missing.len()), (2, 1));
            // python is in the image; where it is not, the structure was checked above all by eye
            if let Ok(o) = std::process::Command::new("python3")
                .args(["-c", "import sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); assert z.testzip() is None; print('\\n'.join(z.namelist()))"])
                .arg(&to)
                .output()
            {
                assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
                let l = String::from_utf8_lossy(&o.stdout).to_string();
                assert_eq!(l.lines().count(), 3, "{l}");
                assert!(l.contains("(2)"), "{l}");
            }
        }
    }
}
