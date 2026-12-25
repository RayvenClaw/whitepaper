//! What is written and kept on the phone besides documents: memos, letters, the address book,
//! templates, receipts read from a QR code, deadlines, and the record of past syncs.
use crate::{
    api::{Net, NetError},
    compose::{self, Letter, Look, Memo},
    store::{About, Filter, Order, Store},
    tls, util,
};
use anyhow::{Context, Result, bail};
use rusqlite::params;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{io::Read, path::Path, time::Duration};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Template {
    pub name: String,
    /// The title of a memo, the subject of a letter.
    pub title: String,
    pub text: String,
}

/// Somebody letters go to. The first line of `address` is the name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Contact {
    pub address: String,
}
impl Contact {
    pub fn name(&self) -> &str {
        self.address.lines().next().unwrap_or("").trim()
    }
}

fn template(name: &str, title: &str, text: &str) -> Template {
    Template {
        name: name.into(),
        title: title.into(),
        text: text.into(),
    }
}

/// Those that come with the app; `{date}` becomes today's date.
fn standard(letters: bool) -> Vec<Template> {
    if letters {
        return vec![
            template(
                "Cancel a contract",
                "Cancellation of contract no. ",
                "Dear Sir or Madam,\n\nI hereby cancel the contract named above with effect from the next possible date.\n\nPlease confirm the cancellation and the date on which the contract ends in writing.\n\nYours faithfully,\n",
            ),
            template(
                "Object to an invoice",
                "Objection to invoice no. ",
                "Dear Sir or Madam,\n\nI object to the invoice named above for the following reason:\n\n\n\nPlease check it and send me a corrected invoice.\n\nYours faithfully,\n",
            ),
            template(
                "Change of address",
                "Change of address",
                "Dear Sir or Madam,\n\nmy address has changed. From {date} on, please write to me at:\n\n\n\nYours faithfully,\n",
            ),
        ];
    }
    vec![
        template(
            "Meeting",
            "Meeting on {date}",
            "## Present\n- \n\n## Topics\n- \n\n## Decisions\n- \n\n## To do\n- [ ] ",
        ),
        template(
            "Phone call",
            "Phone call on {date}",
            "**With:** \n**About:** \n\n\n## Agreed\n- ",
        ),
        template("Checklist", "Checklist", "- [ ] \n- [ ] \n- [ ] "),
        template(
            "Damage or accident",
            "Damage on {date}",
            "**Where:** \n**When:** \n**Who was there:** \n\n## What happened\n\n\n## What is damaged\n- ",
        ),
    ]
}

fn templates_key(letters: bool) -> &'static str {
    if letters {
        "letter_templates"
    } else {
        "memo_templates"
    }
}

impl Store {
    /// A setting kept as JSON; the default if it is not there or not readable.
    pub fn json<T: DeserializeOwned + Default>(&self, key: &str) -> T {
        self.get(key)
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default()
    }
    pub fn set_json(&self, key: &str, v: &impl Serialize) -> Result<()> {
        self.set(key, &serde_json::to_string(v)?)
    }

    // ---- templates and addresses ----

    pub fn templates(&self, letters: bool) -> Vec<Template> {
        match self.get(templates_key(letters)) {
            Some(v) => serde_json::from_str(&v).unwrap_or_else(|_| standard(letters)),
            None => standard(letters),
        }
    }
    /// Add it, or replace the one of that name.
    pub fn save_template(&self, letters: bool, t: Template) -> Result<()> {
        if t.name.trim().is_empty() {
            bail!("The template needs a name.");
        }
        let mut l = self.templates(letters);
        match l.iter_mut().find(|x| x.name == t.name) {
            Some(x) => *x = t,
            None => l.push(t),
        }
        self.set_json(templates_key(letters), &l)
    }
    pub fn remove_template(&self, letters: bool, name: &str) -> Result<()> {
        let mut l = self.templates(letters);
        l.retain(|t| t.name != name);
        self.set_json(templates_key(letters), &l)
    }

    pub fn contacts(&self) -> Vec<Contact> {
        self.json("contacts")
    }
    /// Put `new` in the place of `old`; an empty one of both adds or removes.
    pub fn change_contact(&self, old: &str, new: &str) -> Result<()> {
        let mut l = self.contacts();
        l.retain(|c| c.address != old && c.address != new.trim());
        if !new.trim().is_empty() {
            l.push(Contact {
                address: new.trim().to_string(),
            });
        }
        l.sort_by(|a, b| crate::names::compare(a.name(), b.name()));
        self.set_json("contacts", &l)
    }

    // ---- filing ----

    /// What new documents get unless said otherwise: tags, correspondent and type from the settings.
    pub fn upload_defaults(&self) -> About {
        self.json("upload_about")
    }

    fn file_pdf(&mut self, pdf: &[u8], title: &str, fallback: &str, about: &About) -> Result<i64> {
        let title = title.trim();
        let title = if title.is_empty() { fallback } else { title };
        let name = util::safe_name(&format!("{title}.pdf"), &format!("{fallback}.pdf"));
        self.enqueue_about(&mut &pdf[..], &name, "application/pdf", Some(title), about)
    }
    pub fn file_memo(&mut self, m: &Memo, about: &About) -> Result<i64> {
        self.file_pdf(&compose::memo(m)?, &m.title, "Memo", about)
    }
    pub fn file_letter(&mut self, l: &Letter, about: &About) -> Result<i64> {
        self.file_pdf(&compose::letter(l)?, &l.subject, "Letter", about)
    }

    // ---- the record of syncs ----

    /// Note what happened, without anything secret; only the last ones are kept.
    pub fn log(&self, line: &str) {
        let mut l: Vec<(String, String)> = self.json("log");
        l.push((util::now(), line.to_string()));
        let from = l.len().saturating_sub(200);
        let _ = self.set_json("log", &&l[from..]);
    }

    // ---- space ----

    /// Remove all thumbnails; the next sync gets them again.
    pub fn clear_thumbs(&mut self) -> Result<()> {
        self.clear_files("kind = 'thumb'")
    }
    /// Remove the files of all documents. Details, text and what waits to be sent stay.
    pub fn clear_files_of_docs(&mut self) -> Result<()> {
        self.clear_files("kind <> 'thumb'")
    }
    fn clear_files(&mut self, which: &str) -> Result<()> {
        let l: Vec<(i64, String)> = self
            .db
            .prepare(&format!("SELECT doc, kind FROM files WHERE {which}"))?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (doc, kind) in l {
            let _ = std::fs::remove_file(self.file_path(doc, &kind));
            self.db.execute(
                "DELETE FROM files WHERE doc = ? AND kind = ?",
                params![doc, kind],
            )?;
        }
        Ok(())
    }

    // ---- deadlines ----

    /// Documents whose date in the chosen custom field is `from` or later, the next one first.
    pub fn deadlines(&self, from: &str) -> Result<Vec<(i64, String, String)>> {
        let Some(field) = self
            .get("deadline_field")
            .and_then(|f| f.parse::<i64>().ok())
        else {
            return Ok(vec![]);
        };
        Ok(self
            .db
            .prepare(
                "SELECT d.id, d.title, json_extract(f.value, '$.value') AS day
                 FROM docs d, json_each(coalesce(d.now, d.server), '$.custom_fields') f
                 WHERE d.hidden = 0 AND d.field_count > 0 AND json_extract(f.value, '$.field') = ?1 AND day >= ?2 ORDER BY day, d.id",
            )?
            .query_map(params![field, from], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<_, _>>()?)
    }

    /// Custom fields that hold a date.
    pub fn date_fields(&self) -> Result<Vec<(i64, String)>> {
        Ok(self
            .db
            .prepare("SELECT id, name FROM entities WHERE kind = 'custom_fields' AND json_extract(raw, '$.data_type') = 'date' ORDER BY name COLLATE names")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }

    /// What to tell the user about, each thing once: title, text and the document it is about.
    /// `seen`: the app is open, so new documents need no message.
    pub fn news(&self, today: &str, seen: bool) -> Result<Vec<(String, String, i64)>> {
        let mut out = vec![];
        let top: i64 = self
            .db
            .query_row("SELECT coalesce(max(id), 0) FROM docs", [], |r| r.get(0))?;
        let known: Option<i64> = self.get("told_doc").and_then(|v| v.parse().ok());
        if known.is_none_or(|k| k != top) {
            self.set("told_doc", &top.to_string())?;
        }
        if seen || !self.flag("notify", false) {
            return Ok(out);
        }
        // the first time everything is new, which is no news
        if let Some(k) = known.filter(|_| self.flag("notify_new", true)) {
            let new: Vec<(i64, String)> = self
                .db
                .prepare("SELECT id, title FROM docs WHERE id > ? AND hidden = 0 ORDER BY id DESC")?
                .query_map([k], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            match &new[..] {
                [] => {}
                [(id, t)] => out.push(("New document".to_string(), t.clone(), *id)),
                [(id, t), ..] => out.push((
                    format!("{} new documents", new.len()),
                    format!("{t} and others"),
                    *id,
                )),
            }
        }
        let days: i32 = self
            .get("deadline_days")
            .and_then(|v| v.parse().ok())
            .unwrap_or(3);
        let until = util::add_days(today, days);
        let mut told: Vec<(i64, String)> = self.json("told_deadlines");
        let before = told.clone();
        for (id, title, day) in self.deadlines(today)? {
            if day > until {
                break;
            }
            if !told.contains(&(id, day.clone())) {
                let when = if day == today {
                    "Due today".to_string()
                } else {
                    format!("Due {}", util::nice_date(&day))
                };
                out.push((when, title, id));
                told.push((id, day));
            }
        }
        told.retain(|(_, d)| d.as_str() >= today);
        if told != before {
            self.set_json("told_deadlines", &told)?;
        }
        Ok(out)
    }

    /// The documents whose file is on the phone, for the system's file picker, as JSON.
    pub fn shelf(&self, words: &str) -> Result<String> {
        let f = Filter {
            text: words.to_string(),
            on_phone: true,
            order: Order::Added,
            ..Default::default()
        };
        let mut out = vec![];
        for d in self.list(&f, 5000, 0)? {
            let Some(p) = self.file(d.id, "view") else {
                continue;
            };
            let (name, mime) = self.outside_name(d.id)?;
            // the title is what the user knows it by
            let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
            let time = d
                .created
                .get(..10)
                .unwrap_or("")
                .parse::<jiff::civil::Date>()
                .ok();
            let time = time.and_then(|t| t.to_zoned(jiff::tz::TimeZone::system()).ok());
            out.push(serde_json::json!({
                "id": d.id.to_string(),
                "name": util::safe_name(&format!("{}.{ext}", d.title), &name),
                "mime": mime,
                "size": p.metadata().map(|m| m.len()).unwrap_or(0),
                "time": time.map_or(0, |t| t.timestamp().as_millisecond()),
                "path": p,
                "thumb": self.file(d.id, "thumb").unwrap_or_default(),
            }));
        }
        Ok(serde_json::to_string(&out)?)
    }

    /// The newest documents, by when they came into the archive.
    pub fn recent(&self, n: usize) -> Result<Vec<crate::store::Doc>> {
        let f = Filter {
            order: Order::Added,
            ..Default::default()
        };
        self.list(&f, n, 0)
    }
}

// ---- notes from elsewhere ----

/// A note from a text file or from Google Keep's export. `None`: it was in Keep's trash.
pub fn read_note(name: &str, data: &[u8], look: Look) -> Result<Option<(Memo, Option<String>)>> {
    let text = std::str::from_utf8(data)
        .map_err(|_| anyhow::anyhow!("This is not a text file."))?
        .trim_start_matches('\u{feff}');
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s).to_string();
    if name.to_lowercase().ends_with(".json") {
        let v: Value =
            serde_json::from_str(text).context("This is not a note from Google Keep.")?;
        if !["title", "textContent", "listContent"]
            .iter()
            .any(|k| v.get(k).is_some())
        {
            bail!("This is not a note from Google Keep.");
        }
        if v["isTrashed"] == true {
            return Ok(None);
        }
        let mut t = v["textContent"].as_str().unwrap_or("").to_string();
        for i in v["listContent"].as_array().into_iter().flatten() {
            let mark = if i["isChecked"] == true { "x" } else { " " };
            t += &format!("- [{mark}] {}\n", i["text"].as_str().unwrap_or(""));
        }
        let title = v["title"].as_str().unwrap_or("").trim();
        let title = if title.is_empty() { &stem } else { title };
        let day = v["userEditedTimestampUsec"]
            .as_i64()
            .and_then(|u| jiff::Timestamp::from_microsecond(u).ok())
            .map(|t| util::local_time(&t.to_string())[..10].to_string());
        let m = Memo {
            title: title.to_string(),
            line: day.as_deref().map(util::nice_date).unwrap_or_default(),
            text: t,
            look,
        };
        return Ok(Some((m, day)));
    }
    // a heading in the first line is the title
    let (title, rest) = match text.trim_start().strip_prefix("# ") {
        Some(r) => {
            let (h, rest) = r.split_once('\n').unwrap_or((r, ""));
            (h.trim().to_string(), rest.to_string())
        }
        None => (stem, text.to_string()),
    };
    let m = Memo {
        title,
        line: String::new(),
        text: rest.trim_start_matches(['\r', '\n']).to_string(),
        look,
    };
    Ok(Some((m, None)))
}

// ---- receipts ----

#[derive(Clone, Debug, PartialEq)]
pub enum Receipt {
    /// Where the receipt can be fetched.
    Link(reqwest::Url),
    /// What the code itself says, ready to be filed, and the day.
    Said(Memo, Option<String>),
}

/// The text of the QR code in the photo.
pub fn read_code(photo: &Path) -> Result<String> {
    let img = image::DynamicImage::ImageRgb8(crate::scan::load(photo)?);
    // a code that fills the photo is found best small, a tiny one best large
    for side in [1000, 2000, 700, 3200] {
        let g = if img.width().max(img.height()) > side {
            img.resize(side, side, image::imageops::FilterType::Triangle)
        } else {
            img.clone()
        }
        .into_luma8();
        if let Some(t) = decode(&g) {
            return Ok(t);
        }
    }
    bail!(
        "No QR code was found in the photo. Try again closer, with the whole code in the picture."
    )
}

/// The first QR code in a grey picture that can be read.
pub fn decode(g: &image::GrayImage) -> Option<String> {
    let (w, h) = (g.width() as usize, g.height() as usize);
    let mut p = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| {
        g.get_pixel(x as u32, y as u32).0[0]
    });
    p.detect_grids()
        .into_iter()
        .find_map(|c| c.decode().ok().map(|(_, t)| t))
}

/// What a till's QR code says.
pub fn understand(code: &str, look: Look) -> Receipt {
    let code = code.trim();
    if let Ok(u) = reqwest::Url::parse(code)
        && matches!(u.scheme(), "http" | "https")
        && u.host_str().is_some_and(|h| !h.is_empty())
    {
        return Receipt::Link(u);
    }
    let shown = format!("**The code, as printed:**\n{code}");
    // Austria: _R1-AT1_till_number_time_five amounts_…
    let f: Vec<&str> = code.split('_').collect();
    if code.starts_with("_R1-") && f.len() >= 10 {
        let cents = |s: &str| {
            let s = s.replace(',', ".");
            s.parse::<f64>().ok().map(|v| (v * 100.0).round() as i64)
        };
        let names = ["20 %", "10 %", "13 %", "0 %", "19 %"];
        let amounts: Vec<Option<i64>> = f[5..10].iter().map(|a| cents(a)).collect();
        if amounts.iter().all(Option::is_some) && util::valid_date(f[4].get(..10).unwrap_or("")) {
            let euro = |c: i64| {
                format!(
                    "{}{},{:02} €",
                    if c < 0 { "-" } else { "" },
                    c.abs() / 100,
                    c.abs() % 100
                )
            };
            let sum: i64 = amounts.iter().flatten().sum();
            let day = f[4][..10].to_string();
            let mut t = format!(
                "**Total: {}**\n\n**Receipt number:** {}\n**Till:** {}\n**Time:** {}\n\n",
                euro(sum),
                f[3],
                f[2],
                f[4].replace('T', " ")
            );
            for (n, a) in names.iter().zip(amounts.iter().flatten()) {
                if *a != 0 {
                    t += &format!("- With {n} tax: {}\n", euro(*a));
                }
            }
            t += &format!("\n{shown}");
            let m = Memo {
                title: format!("Receipt {}, {}", util::nice_date(&day), euro(sum)),
                line: String::new(),
                text: t,
                look,
            };
            return Receipt::Said(m, Some(day));
        }
    }
    let m = Memo {
        title: format!("Receipt {}", util::nice_date(&util::today())),
        line: String::new(),
        text: shown,
        look,
    };
    Receipt::Said(m, None)
}

/// What the address of a receipt led to.
#[derive(Debug)]
pub enum Got {
    /// Its name, kind and bytes.
    File(String, &'static str, Vec<u8>),
    /// A page for the browser.
    Page,
}

/// Fetch a receipt from a shop. Nothing about the user's own server is sent there.
pub fn fetch_receipt(url: &reqwest::Url, data_dir: &Path) -> Net<Got> {
    let (cfg, _) = tls::config(data_dir, None)?;
    let http = reqwest::blocking::Client::builder()
        .tls_backend_preconfigured(cfg)
        .user_agent("Mozilla/5.0 (Android) whitepaper")
        .timeout(Duration::from_secs(40))
        .build()
        .map_err(|e| NetError::Local(e.to_string()))?;
    let get = |u: &reqwest::Url| -> Net<(reqwest::Url, Vec<u8>)> {
        let gone = |_| NetError::Offline("The shop's server cannot be reached.".into());
        let r = http.get(u.clone()).send().map_err(gone)?;
        if !r.status().is_success() {
            let m = format!("The shop's server answered with an error ({}).", r.status());
            return Err(NetError::Refused(r.status().as_u16(), m));
        }
        let at = r.url().clone();
        let mut b = vec![];
        r.take(20_000_000)
            .read_to_end(&mut b)
            .map_err(|_| NetError::Offline("The connection to the shop was lost.".into()))?;
        Ok((at, b))
    };
    let file = |u: &reqwest::Url, b: Vec<u8>| {
        let name = u
            .path_segments()
            .and_then(|mut s| s.next_back())
            .unwrap_or("");
        let mime = crate::render::sniff(&b[..b.len().min(64)], "")
            .filter(|m| *m == "application/pdf" || m.starts_with("image/"))?;
        Some((name.to_string(), mime, b))
    };
    let (at, body) = get(url)?;
    let html = String::from_utf8_lossy(&body[..body.len().min(2_000_000)]).to_string();
    if let Some((n, m, b)) = file(&at, body) {
        return Ok(Got::File(n, m, b));
    }
    // a page around it: the first link to a PDF
    let link = html
        .split(['"', '\''])
        .find(|s| {
            s.len() < 2000
                && s.to_lowercase()
                    .split(['?', '#'])
                    .next()
                    .is_some_and(|p| p.ends_with(".pdf"))
        })
        .and_then(|s| at.join(&s.replace("&amp;", "&")).ok())
        // the page may not lead back to an unprotected address
        .filter(|u| u.scheme() == "https" || u.scheme() == at.scheme());
    if let Some(u) = link
        && let Ok((at, b)) = get(&u)
        && let Some((n, m, b)) = file(&at, b)
    {
        return Ok(Got::File(n, m, b));
    }
    Ok(Got::Page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{
        put_doc, put_entity,
        tests::{TempDir, server_doc},
    };
    use serde_json::json;

    #[test]
    fn notes_come_in_with_title_boxes_and_day() {
        let l = Look::default();
        let keep = json!({"title": "Shopping", "isTrashed": false, "userEditedTimestampUsec": 1_780_000_000_000_000i64,
            "listContent": [{"text": "milk", "isChecked": true}, {"text": "bread", "isChecked": false}]});
        let (m, day) = read_note("x.json", keep.to_string().as_bytes(), l)
            .unwrap()
            .unwrap();
        assert_eq!(m.title, "Shopping");
        assert_eq!(m.text, "- [x] milk\n- [ ] bread\n");
        assert!(day.unwrap().starts_with("2026-05-2"));
        let trashed = json!({"title": "x", "isTrashed": true});
        assert!(
            read_note("x.json", trashed.to_string().as_bytes(), l)
                .unwrap()
                .is_none()
        );
        assert!(read_note("x.json", b"{\"a\": 1}", l).is_err());
        let (m, _) = read_note("a.md", b"# Plan\n\none", l).unwrap().unwrap();
        assert_eq!((m.title.as_str(), m.text.as_str()), ("Plan", "one"));
        let (m, _) = read_note("My list.txt", b"one", l).unwrap().unwrap();
        assert_eq!((m.title.as_str(), m.text.as_str()), ("My list", "one"));
    }

    #[test]
    fn austrian_receipts_are_understood() {
        let code =
            "_R1-AT1_KASSE-7_10432_2026-12-22T18:04:11_24,90_3,20_0,00_0,00_-1,00_4x==_1a_sig_sig";
        let Receipt::Said(m, day) = understand(code, Look::default()) else {
            panic!()
        };
        assert_eq!(m.title, "Receipt 22 Dec 2026, 27,10 €");
        assert_eq!(day.as_deref(), Some("2026-12-22"));
        assert!(m.text.contains("With 10 % tax: 3,20 €") && m.text.contains("-1,00 €"));
        assert_eq!(compose::lost(&m.text), "");
        assert!(matches!(
            understand("https://shop.example/r/1", Look::default()),
            Receipt::Link(_)
        ));
        assert!(matches!(
            understand("hello", Look::default()),
            Receipt::Said(_, None)
        ));
        assert!(matches!(
            understand("file:///etc/passwd", Look::default()),
            Receipt::Said(..)
        ));
    }

    #[test]
    fn templates_and_addresses_are_kept() {
        let d = TempDir::new();
        let s = Store::open(&d.0).unwrap();
        let n = s.templates(true).len();
        s.save_template(true, template("Mine", "a", "b")).unwrap();
        s.save_template(true, template("Mine", "a", "c")).unwrap();
        assert_eq!(s.templates(true).len(), n + 1);
        assert_eq!(s.templates(true)[n].text, "c");
        s.remove_template(true, "Cancel a contract").unwrap();
        assert_eq!(s.templates(true).len(), n);
        s.change_contact("", "Zoe\nStreet 1").unwrap();
        s.change_contact("", "Anna\nStreet 2").unwrap();
        s.change_contact("Zoe\nStreet 1", "Bob\nStreet 1").unwrap();
        let names: Vec<_> = s.contacts().iter().map(|c| c.name().to_string()).collect();
        assert_eq!(names, ["Anna", "Bob"]);
        s.change_contact("Anna\nStreet 2", "").unwrap();
        assert_eq!(s.contacts().len(), 1);
    }

    #[test]
    fn news_come_once() {
        let d = TempDir::new();
        let s = Store::open(&d.0).unwrap();
        s.set("notify", "1").unwrap();
        s.set("deadline_field", "4").unwrap();
        let field = json!({"id": 4, "name": "Due", "data_type": "date"});
        put_entity(&s.db, "custom_fields", &field).unwrap();
        assert_eq!(s.date_fields().unwrap(), [(4, "Due".to_string())]);
        let mut a = server_doc(1, "Bill");
        a["custom_fields"] = json!([{"field": 4, "value": "2026-12-25"}, {"field": 5, "value": 3}]);
        put_doc(&s.db, &a).unwrap();
        let mut b = server_doc(2, "Later");
        b["custom_fields"] = json!([{"field": 4, "value": "2027-02-01"}]);
        put_doc(&s.db, &b).unwrap();
        let n = s.news("2026-12-23", false).unwrap();
        assert_eq!(n, [("Due 25 Dec 2026".into(), "Bill".into(), 1)]);
        assert!(s.news("2026-12-24", false).unwrap().is_empty());
        put_doc(&s.db, &server_doc(3, "New")).unwrap();
        assert_eq!(
            s.news("2026-12-24", false).unwrap(),
            [("New document".into(), "New".into(), 3)]
        );
        put_doc(&s.db, &server_doc(4, "Seen")).unwrap();
        assert!(s.news("2026-12-24", true).unwrap().is_empty());
        assert!(s.news("2026-12-24", false).unwrap().is_empty());
        assert_eq!(s.deadlines("2026-12-26").unwrap().len(), 1);
    }

    #[test]
    fn a_code_in_a_crooked_photo_is_read() {
        const CODE: &str = "#######.#...##....#######\
            #.....#...#.###.#.#.....#\
            #.###.#..#..##.#..#.###.#\
            #.###.#..###.#.##.#.###.#\
            #.###.#..##..##.#.#.###.#\
            #.....#...##..#...#.....#\
            #######.#.#.#.#.#.#######\
            ........#.##.##..........\
            ##.##.#..###..###.#.....#\
            #.#..#..#####.##...#####.\
            #.#.###...##...#.#.#.#..#\
            .###...#.####.#.###..####\
            ###.#.##.#.#..#...#.....#\
            #.#.....##.##.###...#..#.\
            ####..#.#.#...##.#..#####\
            #.##...##.#.#....#.#.##.#\
            #.###.###.##.#.######.##.\
            ........##..#.#.#...#.##.\
            #######..#.#..#.#.#.#...#\
            #.....#....#.####...#..#.\
            #.###.#.###....######..#.\
            #.###.#.#######..##....##\
            #.###.#..#.###..#...#####\
            #.....#.#..#..#..####.###\
            #######.####..#####..#..#";
        let n = CODE.len().isqrt();
        // turned by some degrees, on a grey counter, darker towards one side
        let (sin, cos) = 0.2f32.sin_cos();
        let img = image::RgbImage::from_fn(1600, 1200, |x, y| {
            let (dx, dy) = (x as f32 - 700.0, y as f32 - 560.0);
            let at = |v: f32| (v / 14.0 + n as f32 / 2.0).floor();
            let (u, v) = (at(dx * cos + dy * sin), at(dy * cos - dx * sin));
            let paper = |w: f32| w >= -4.0 && w < n as f32 + 4.0;
            let inside = |w: f32| w >= 0.0 && w < n as f32;
            let ink =
                inside(u) && inside(v) && CODE.as_bytes()[v as usize * n + u as usize] == b'#';
            let tone = if ink {
                40.0
            } else if paper(u) && paper(v) {
                235.0
            } else {
                120.0
            };
            image::Rgb([(tone * (1.0 - x as f32 / 4000.0)) as u8; 3])
        });
        let d = TempDir::new();
        let s = Store::open(&d.0).unwrap();
        let p = s.start_capture(None).unwrap();
        img.save(&p).unwrap();
        let code = s.finish_receipt().unwrap().unwrap();
        assert_eq!(code, "https://shop.example/r/4711?x=1");
        assert!(!p.exists() && s.get("capture").is_none());
        // seen by the scanner while it is pointed at the code
        let p = s.start_capture(None).unwrap();
        let gray = image::imageops::grayscale(&img);
        let small = image::imageops::thumbnail(&gray, 1280, 960);
        assert!(!crate::live::code(&image::GrayImage::new(640, 480), &p).unwrap() && !p.exists());
        assert!(crate::live::code(&small, &p).unwrap());
        assert_eq!(s.finish_receipt().unwrap().unwrap(), code);
        let p = s.start_capture(None).unwrap();
        image::RgbImage::new(300, 300).save(&p).unwrap();
        assert!(
            s.finish_receipt()
                .unwrap_err()
                .to_string()
                .contains("No QR code")
        );
    }
}
