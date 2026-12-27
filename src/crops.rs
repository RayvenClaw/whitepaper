//! Cutting pages to the paper: which part of a page's picture is kept, the picture a PDF page consists of,
//! and the API to accept, change or undo a proposal (found by `sheet`).
//!
//! Only the archive version is cut. The original stays as it was sent, so everything here can be undone.
use crate::api::extract::{Json, Path};
use crate::{
    api::{documents, util::*},
    auth::AuthUser,
    clean, creases,
    error::{ApiError, ApiResult},
    ingest::{self, Src},
    looks::Looks,
    ocr::Word,
    pdfgen::{self, Glyphs},
    sheet::{self, Corners, WHOLE},
    sql::Pool,
    state::AppState,
};
use anyhow::{Context, Result, anyhow, bail};
use axum::{
    extract::{Query, State},
    http::header,
    response::{IntoResponse, Response},
};
use image::{DynamicImage, codecs::jpeg::JpegEncoder};
use lopdf::{
    Dictionary, Document, Object, ObjectId, Stream,
    content::{Content, Operation},
};
use serde_json::{Value, json};
use std::collections::HashMap;

// ---- what is stored --------------------------------------------------------------------------------------

/// Pages somebody has decided on, or was asked about: `Some` is cut that way, `None` stays as it is.
pub type Known = HashMap<u32, Option<Corners>>;

/// What somebody chose for the pages of a document.
#[derive(Default)]
pub struct Chosen {
    pub cuts: Known,
    pub looks: Looks,
}

impl Chosen {
    pub async fn of(pool: &Pool, id: i64) -> Result<Chosen> {
        Ok(Chosen {
            cuts: known(pool, id).await?,
            looks: crate::looks::known(pool, id).await?,
        })
    }
    pub fn cut(&self, page: u32) -> Option<&Corners> {
        self.cuts.get(&page)?.as_ref()
    }
    /// The page as it is wanted, but not cleaned up yet: cut, and without its creases.
    pub fn sheet(&self, page: u32, s: Src) -> Src {
        match (self.cut(page), self.smooth(page)) {
            (c, true) => smoothed(&s, c.unwrap_or(&WHOLE)),
            (Some(c), false) => cut(&s, c),
            (None, false) => s,
        }
    }
    pub fn smooth(&self, page: u32) -> bool {
        self.looks.get(&page).is_some_and(|c| c.smooth)
    }
    /// Whether the page is to be another one than in the original.
    pub fn changes(&self, page: u32) -> bool {
        self.cut(page).is_some() || self.looks.contains_key(&page)
    }
}

pub async fn known(pool: &Pool, id: i64) -> Result<Known> {
    Ok(rows(pool, id)
        .await?
        .into_iter()
        .map(|(page, c, state)| (page, (state == "applied").then_some(c)))
        .collect())
}

async fn rows(pool: &Pool, id: i64) -> Result<Vec<(u32, Corners, String)>> {
    crate::sql::query(
        "SELECT page, corners, state FROM page_crops WHERE document_id = ? ORDER BY page",
    )
    .bind(id)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|r| {
        let c: String = r.get("corners");
        Ok((
            r.get::<i64, _>("page") as u32,
            serde_json::from_str(&c)?,
            r.get("state"),
        ))
    })
    .collect()
}

async fn put(pool: &Pool, id: i64, page: u32, c: &Corners, state: &str) -> Result<()> {
    crate::sql::query(
        "INSERT OR REPLACE INTO page_crops (document_id, page, corners, state) VALUES (?,?,?,?)",
    )
    .bind(id)
    .bind(page as i64)
    .bind(serde_json::to_string(c)?)
    .bind(state)
    .execute(pool)
    .await?;
    Ok(())
}

/// Remember what was found, for pages nothing is known about yet.
pub async fn suggest(pool: &Pool, id: i64, found: &[(u32, Corners)]) -> Result<()> {
    for (page, c) in found {
        crate::sql::query("INSERT OR IGNORE INTO page_crops (document_id, page, corners, state) VALUES (?,?,?,'suggested')")
            .bind(id).bind(*page as i64).bind(serde_json::to_string(c)?).execute(pool).await?;
    }
    Ok(())
}

/// The pages of the original were turned clockwise.
pub async fn pages_turned(pool: &Pool, id: i64, quarters: i64) -> Result<()> {
    for (page, c, state) in rows(pool, id).await? {
        put(pool, id, page, &sheet::turn(&c, quarters), &state).await?;
    }
    Ok(())
}

/// Pages of the original were deleted: the others move up.
pub async fn pages_deleted(pool: &Pool, id: i64, gone: &[u32]) -> Result<()> {
    let all = rows(pool, id).await?;
    forget(pool, id).await?;
    for (page, c, state) in all.into_iter().filter(|r| !gone.contains(&r.0)) {
        let gone: std::collections::HashSet<_> = gone.iter().filter(|g| **g < page).collect();
        put(pool, id, page - gone.len() as u32, &c, &state).await?;
    }
    Ok(())
}

/// The original was replaced by what the archive version showed.
pub async fn forget(pool: &Pool, id: i64) -> Result<()> {
    crate::sql::query("DELETE FROM page_crops WHERE document_id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// For `whitepaper export`, in the form `import` takes.
pub async fn export(pool: &Pool, id: i64) -> Result<Value> {
    Ok(rows(pool, id)
        .await?
        .into_iter()
        .map(|(page, corners, state)| json!({"page": page, "corners": corners, "state": state}))
        .collect())
}

/// What `export` wrote, as page, corners and state for the database; anything else is left out.
pub fn exported(v: &Value) -> Vec<(i64, String, String)> {
    let one = |c: &Value| {
        let state = c["state"]
            .as_str()
            .filter(|s| ["suggested", "applied", "dismissed"].contains(s))?;
        let corners = serde_json::to_string(&corners_of(&c["corners"])?).ok()?;
        Some((c["page"].as_i64()?, corners, state.to_string()))
    };
    v.as_array().into_iter().flatten().filter_map(one).collect()
}

pub fn corners_of(v: &Value) -> Option<Corners> {
    serde_json::from_value(v.clone()).ok().filter(sheet::usable)
}

// ---- pages of a PDF --------------------------------------------------------------------------------------

/// What a page draws, as far as it matters for telling a scan from a page of text.
#[derive(Default)]
struct Drawn {
    images: usize,
    /// The last image, if it is one of the page itself.
    id: Option<ObjectId>,
    /// Where on the page it is.
    at: Rect,
    /// Its size in points, and whether it stands upright.
    size: (f32, f32),
    upright: bool,
    /// Nothing of it is cut off by the edge of the page or a clipping path.
    whole: bool,
    /// Contents placed on the page, each of which may place others.
    forms: usize,
    /// Bytes of content looked at.
    read: usize,
    /// Bytes of text that can be seen, i.e. not the invisible layer of a scan.
    text: usize,
}

type Matrix = [f32; 6];
/// A few kilobytes can unpack to gigabytes: no page draws more than this.
const MAX_CONTENT: usize = 64 << 20;
const MAX_FORMS: usize = 500;

/// Left, bottom, right, top.
pub type Rect = [f32; 4];
const UNIT: [(f32, f32); 4] = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];

/// The part of the graphics state that matters here.
#[derive(Clone, Copy)]
struct Pen {
    at: Matrix,
    /// Text rendering mode; 3 and 7 are invisible.
    mode: i64,
    clip: Rect,
}

/// The box around some points of a drawing, on the page.
fn place(m: Matrix, points: &[(f32, f32)]) -> Rect {
    points
        .iter()
        .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |r, (x, y)| {
            let (x, y) = (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
            [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)]
        })
}

fn meet(a: Rect, b: Rect) -> Rect {
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]
}

fn area(r: Rect) -> f32 {
    (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0)
}

/// The part of the page that is shown: another program may have cropped it already.
fn shown_box(doc: &Document, page: ObjectId) -> Option<Rect> {
    let find = |key: &[u8]| {
        let mut at = page;
        for _ in 0..16 {
            let d = doc.get_dictionary(at).ok()?;
            let found = d.get(key).ok().and_then(|o| doc.dereference(o).ok());
            if let Some(a) = found.and_then(|o| o.1.as_array().ok()) {
                let v: Vec<f32> = a.iter().filter_map(|o| o.as_float().ok()).collect();
                let v: Rect = v.try_into().ok()?;
                return Some(place(
                    [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    &[(v[0], v[1]), (v[2], v[3])],
                ));
            }
            at = d.get(b"Parent").ok()?.as_reference().ok()?;
        }
        None
    };
    let media = find(b"MediaBox")?;
    let shown = find(b"CropBox").map_or(media, |c| meet(media, c));
    Some(if area(shown) > 0.0 { shown } else { media })
}

/// Its size in points, the way round it is shown.
pub fn shown_size(doc: &Document, page: ObjectId) -> Option<(f32, f32)> {
    let r = shown_box(doc, page)?;
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    Some(if ingest::pdf_turns(doc, page) % 2 == 1 {
        (h, w)
    } else {
        (w, h)
    })
}

fn times(m: Matrix, n: Matrix) -> Matrix {
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

fn matrix(v: &[Object]) -> Option<Matrix> {
    let v: Vec<f32> = v.iter().filter_map(|o| o.as_float().ok()).collect();
    v.try_into().ok()
}

fn dict_in<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    doc.dereference(d.get(key).ok()?).ok()?.1.as_dict().ok()
}

impl Drawn {
    fn of(doc: &Document, page: ObjectId) -> Result<Drawn> {
        let shown = shown_box(doc, page).ok_or_else(|| anyhow!("page has no size"))?;
        let (direct, ids) = doc.get_page_resources(page)?;
        let res: Vec<&Dictionary> = direct
            .into_iter()
            .chain(ids.iter().filter_map(|i| doc.get_dictionary(*i).ok()))
            .collect();
        let mut out = Drawn::default();
        let start = Pen {
            at: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            mode: 0,
            clip: shown,
        };
        out.walk(
            doc,
            &doc.get_page_content_with_limit(page, MAX_CONTENT)?,
            &res,
            start,
            area(shown),
            0,
        );
        Ok(out)
    }

    fn image(&mut self, now: &Pen, page_area: f32, id: Option<ObjectId>) {
        let m = now.at;
        self.at = place(m, &UNIT);
        self.size = (m[0].hypot(m[1]), m[2].hypot(m[3]));
        self.upright =
            m[1].abs() + m[2].abs() < 0.01 * (m[0].abs() + m[3].abs()) && m[0] > 0.0 && m[3] > 0.0;
        let seen = area(meet(self.at, now.clip));
        self.whole = seen >= 0.97 * self.size.0 * self.size.1;
        if seen >= 0.9 * page_area {
            // covers everything drawn before
            (self.images, self.text) = (0, 0);
        }
        self.images += 1;
        self.id = id;
    }

    fn walk(
        &mut self,
        doc: &Document,
        content: &[u8],
        res: &[&Dictionary],
        start: Pen,
        page_area: f32,
        depth: u8,
    ) {
        self.read += content.len();
        let Ok(content) = Content::decode(content) else {
            return;
        };
        let mut now = start;
        // the box around the path being made, and whether it will clip
        let (mut path, mut clips): (Option<Rect>, bool) = (None, false);
        let mut kept = vec![];
        for op in &content.operations {
            match op.operator.as_str() {
                "q" => kept.push(now),
                "Q" => now = kept.pop().unwrap_or(now),
                "cm" => {
                    if let Some(m) = matrix(&op.operands) {
                        now.at = times(m, now.at);
                    }
                }
                "m" | "l" | "c" | "v" | "y" | "re" => {
                    let v: Vec<f32> = op
                        .operands
                        .iter()
                        .filter_map(|o| o.as_float().ok())
                        .collect();
                    let points: Vec<(f32, f32)> = match (op.operator.as_str(), &v[..]) {
                        ("re", &[x, y, w, h]) => {
                            vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
                        }
                        ("re", _) => continue,
                        _ => v.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect(),
                    };
                    let r = place(now.at, &points);
                    path = Some(path.map_or(r, |p| {
                        [
                            p[0].min(r[0]),
                            p[1].min(r[1]),
                            p[2].max(r[2]),
                            p[3].max(r[3]),
                        ]
                    }));
                }
                "W" | "W*" => clips = true,
                "n" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "S" | "s" => {
                    if clips && let Some(p) = path {
                        now.clip = meet(now.clip, p);
                    }
                    (path, clips) = (None, false);
                }
                "Tr" => {
                    now.mode = op
                        .operands
                        .first()
                        .and_then(|o| o.as_i64().ok())
                        .unwrap_or(0)
                }
                "Tj" | "TJ" | "'" | "\"" if now.mode != 3 && now.mode != 7 => {
                    self.text += op.operands.iter().map(text_len).sum::<usize>();
                }
                "BI" => self.image(&now, page_area, None),
                "Do" => {
                    let Some(name) = op.operands.first().and_then(|o| o.as_name().ok()) else {
                        continue;
                    };
                    let Some(id) = res
                        .iter()
                        .filter_map(|r| dict_in(doc, r, b"XObject"))
                        .find_map(|x| x.get(name).ok()?.as_reference().ok())
                    else {
                        continue;
                    };
                    let Some(s) = doc.get_object(id).ok().and_then(|o| o.as_stream().ok()) else {
                        continue;
                    };
                    match s.dict.get(b"Subtype").and_then(|t| t.as_name()) {
                        Ok(b"Image") => self.image(&now, page_area, (depth == 0).then_some(id)),
                        Ok(b"Form")
                            if depth < 4 && self.forms < MAX_FORMS && self.read < MAX_CONTENT =>
                        {
                            self.forms += 1;
                            let own = s
                                .dict
                                .get(b"Matrix")
                                .and_then(|m| m.as_array())
                                .ok()
                                .and_then(|m| matrix(m));
                            let mut inside = now;
                            inside.at = own.map_or(now.at, |m| times(m, now.at));
                            let inner = dict_in(doc, &s.dict, b"Resources");
                            let res = inner.map_or(res.to_vec(), |r| vec![r]);
                            if let Ok(c) = s.get_plain_content_with_limit(MAX_CONTENT / 8) {
                                self.walk(doc, &c, &res, inside, page_area, depth + 1);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
}

impl Drawn {
    fn is_scan(&self, doc: &Document, page: ObjectId) -> bool {
        let page_area = shown_box(doc, page).map_or(f32::MAX, area);
        self.images == 1 && self.text == 0 && self.size.0 * self.size.1 >= 0.3 * page_area
    }
}

fn text_len(o: &Object) -> usize {
    match o {
        Object::String(s, _) => s.len(),
        Object::Array(a) => a.iter().map(text_len).sum(),
        _ => 0,
    }
}

/// So many bytes of text make a page one of text.
const TEXT: usize = 20;

/// Is the page one big picture, so that looking for the paper in it makes sense? Reads no pixels.
pub fn is_scan(doc: &Document, page: ObjectId) -> bool {
    // a page that places nothing needs no closer look
    let places = |r: &Dictionary| dict_in(doc, r, b"XObject").is_some_and(|x| !x.is_empty());
    let any = doc.get_page_resources(page).is_ok_and(|(direct, ids)| {
        direct.is_some_and(places) || ids.iter().any(|i| doc.get_dictionary(*i).is_ok_and(places))
    });
    any && Drawn::of(doc, page).is_ok_and(|d| d.is_scan(doc, page))
}

/// Whether the page has no text that can be seen: what it has is what a program recognised on a scan.
pub fn only_hidden_text(doc: &Document, page: ObjectId) -> bool {
    Drawn::of(doc, page).is_ok_and(|d| d.images > 0 && d.text < TEXT)
}

/// A page that is a scan or a photo as one picture. Corners refer to it. Fails for pages of text: they
/// would lose their text.
pub fn page_picture(doc: &Document, bytes: &[u8], idx: usize, page: ObjectId) -> Result<Src> {
    page_picture_at(doc, bytes, idx, page).map(|p| p.0)
}

/// The same, and where on the page the picture is.
pub fn page_picture_at(
    doc: &Document,
    bytes: &[u8],
    idx: usize,
    page: ObjectId,
) -> Result<(Src, Rect)> {
    let d = Drawn::of(doc, page)?;
    if d.text >= TEXT {
        bail!("the page is text, not a picture");
    }
    let shown = shown_size(doc, page).ok_or_else(|| anyhow!("page has no size"))?;
    if d.is_scan(doc, page) && d.upright && d.whole {
        let turned = ingest::pdf_turns(doc, page) % 2 == 1;
        let (w, h) = if turned { (d.size.1, d.size.0) } else { d.size };
        if let Ok(mut s) = ingest::pdf_page_image(doc, page, d.id) {
            // a picture with a margin around it, or of another shape than the page: the margin is no part of it
            if w * h < 0.97 * shown.0 * shown.1 {
                s.size_pt = Some((w, h));
            }
            return Ok((s, d.at));
        }
    }
    drawn(doc, bytes, idx, page)
}

/// Any page the way a reader shows it, and where on the page that is.
pub fn drawn(doc: &Document, bytes: &[u8], idx: usize, page: ObjectId) -> Result<(Src, Rect)> {
    let at = shown_box(doc, page).context("page has no size")?;
    let img = crate::render::render_page(bytes, idx as i32, 2480).context("rasterising failed")?;
    let size_pt = shown_size(doc, page);
    Ok((
        Src {
            img,
            jpeg: None,
            size_pt,
        },
        at,
    ))
}

/// Puts words over a page that stays as it is, for readers to find and mark them: nothing of it gets worse or larger, and
/// links and bookmarks stay. The words are those of the picture `size` pixels large that shows the part `at` of the page
/// after `turns` quarter turns; the page is turned the same way.
pub fn lay_over(
    doc: &mut Document,
    page: ObjectId,
    glyphs: &mut Glyphs,
    words: &[Word],
    size: (u32, u32),
    at: Rect,
    turns: u8,
) -> Result<()> {
    let turns = (ingest::pdf_turns(doc, page) + turns) % 4;
    let (w, h) = (at[2] - at[0], at[3] - at[1]);
    let (w, h) = if turns % 2 == 1 { (h, w) } else { (w, h) };
    // from where a reader sees it to where the page has it
    let m: Matrix = match turns {
        0 => [1.0, 0.0, 0.0, 1.0, at[0], at[1]],
        1 => [0.0, 1.0, -1.0, 0.0, at[2], at[1]],
        2 => [-1.0, 0.0, 0.0, -1.0, at[2], at[3]],
        _ => [0.0, -1.0, 1.0, 0.0, at[0], at[3]],
    };
    let mut ops = vec![
        Operation::new("Q", vec![]),
        Operation::new("q", vec![]),
        Operation::new("cm", m.iter().map(|v| (*v).into()).collect()),
    ];
    let scale = (w / size.0 as f32, h / size.1 as f32);
    ops.extend(glyphs.layer(words, scale, h));
    ops.push(Operation::new("Q", vec![]));
    let before = Stream::new(Dictionary::new(), b"q".to_vec());
    let mut after = Stream::new(Dictionary::new(), Content { operations: ops }.encode()?);
    after.compress()?;

    // these may be shared with other pages or inherited
    let (own, others) = doc.get_page_resources(page)?;
    let mut resources = match (own, others.first()) {
        (Some(r), _) => r.clone(),
        (None, Some(id)) => doc.get_dictionary(*id)?.clone(),
        (None, None) => Dictionary::new(),
    };
    let mut fonts = dict_in(doc, &resources, b"Font")
        .cloned()
        .unwrap_or_default();
    fonts.set(pdfgen::FONT, glyphs.font());
    resources.set("Font", fonts);

    let old = match doc.get_dictionary(page)?.get(b"Contents") {
        Ok(o) => match (o, doc.dereference(o)?.1) {
            (_, Object::Array(a)) => a.clone(),
            (o, _) => vec![o.clone()],
        },
        Err(_) => vec![],
    };
    let mut contents = vec![doc.add_object(before).into()];
    contents.extend(old);
    contents.push(doc.add_object(after).into());
    let d = doc.get_dictionary_mut(page)?;
    d.set("Contents", contents);
    d.set("Resources", resources);
    d.set("Rotate", i64::from(turns) * 90);
    Ok(())
}

/// The size on paper of a part of a page: every bit of it stays as large as it was.
fn size_of(img: &DynamicImage, from: &Src) -> Option<(f32, f32)> {
    let (w, h) = from.size_pt?;
    let k = (w / from.img.width() as f32).min(h / from.img.height() as f32);
    Some((img.width() as f32 * k, img.height() as f32 * k))
}

/// The part of a page that is kept, as if it had never been folded. For pages that are cleaned up afterwards.
fn smoothed(s: &Src, c: &Corners) -> Src {
    let img = DynamicImage::ImageRgb8(creases::smooth(&sheet::opaque(&s.img), c));
    Src {
        size_pt: size_of(&img, s),
        jpeg: None,
        img,
    }
}

/// The part of a page that is kept. Its size on paper stays what it was.
pub fn cut(s: &Src, c: &Corners) -> Src {
    let img = sheet::cut(&s.img, c);
    let size_pt = size_of(&img, s);
    // without one the picture is stored as it is, e.g. if it is too long for a JPEG
    let jpeg = match img.color().has_color() {
        true => jpeg(&img, 90).ok(),
        false => None,
    };
    Src { img, jpeg, size_pt }
}

pub fn jpeg(img: &DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let mut out = vec![];
    img.write_with_encoder(JpegEncoder::new_with_quality(&mut out, quality))?;
    Ok(out)
}

/// Put the only page of `with` in the place of a page.
pub fn replace_page(doc: &mut Document, page: ObjectId, with: &[u8]) -> Result<()> {
    let mut new = Document::load_mem(with)?;
    new.renumber_objects_with(doc.max_id + 1);
    let id = *new
        .get_pages()
        .get(&1)
        .ok_or_else(|| anyhow!("no page to put in"))?;
    let from = new.get_dictionary(id)?.clone();
    doc.max_id = new.max_id;
    doc.objects.extend(new.objects);
    let to = doc.get_dictionary_mut(page)?;
    // what belongs to the old content: boxes, annotations at their places, the structure of its text
    for key in [
        "Annots",
        "TrimBox",
        "BleedBox",
        "ArtBox",
        "Thumb",
        "StructParents",
        "UserUnit",
    ] {
        to.remove(key.as_bytes());
    }
    for key in ["MediaBox", "Contents", "Resources"] {
        to.set(key, from.get(key.as_bytes())?.clone());
    }
    // said here, as they may be inherited
    to.set("CropBox", from.get(b"MediaBox")?.clone());
    to.set("Rotate", 0);
    Ok(())
}

// ---- API -------------------------------------------------------------------------------------------------

pub struct File {
    mime: String,
    path: std::path::PathBuf,
    pub pages: i64,
}

pub async fn file(st: &AppState, u: &AuthUser, id: i64) -> ApiResult<File> {
    u.require("view_document")?;
    let r = documents::load_row(st, u, id, false).await?;
    Ok(File {
        mime: r.get("mime_type"),
        path: st.cfg.originals_dir().join(r.get::<String, _>("filename")),
        pages: r.get::<Option<i64>, _>("page_count").unwrap_or(0),
    })
}

/// The pages of the original that are pictures, not text. Reads no pixels.
pub fn pictures(f: &File) -> Result<Vec<u32>> {
    if f.mime.starts_with("image/") {
        return Ok((1..=f.pages.max(1) as u32).collect());
    }
    if f.mime != "application/pdf" {
        return Ok(vec![]);
    }
    let doc = Document::load(&f.path).context("reading PDF")?;
    Ok(doc
        .get_pages()
        .into_iter()
        .filter(|(_, id)| Drawn::of(&doc, *id).is_ok_and(|d| d.images > 0 && d.text < TEXT))
        .map(|(n, _)| n)
        .collect())
}

/// One page of the original as a picture.
fn picture(f: &File, page: u32) -> Result<Src> {
    let bytes = std::fs::read(&f.path)?;
    let idx = page.checked_sub(1).context("pages start at 1")? as usize;
    if f.mime == "application/pdf" {
        let doc = Document::load_mem(&bytes).context("reading PDF")?;
        let pid = *doc.get_pages().get(&page).context("no such page")?;
        page_picture(&doc, &bytes, idx, pid)
    } else if f.mime.starts_with("image/") {
        ingest::decode_pages(&bytes, &f.mime)?
            .nth(idx)
            .context("no such page")?
    } else {
        bail!("only pictures and PDFs can be cut")
    }
}

pub async fn get(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let f = file(&st, &u, id).await?;
    Ok(Json(
        json!({"page_count": f.pages, "pages": export(&st.pool, id).await?}),
    ))
}

/// A page before cutting, or with `corners` (eight numbers) what cutting it that way gives, and with `look` (and
/// `smooth=1`) what cleaning it up gives.
pub async fn image(
    State(st): State<AppState>,
    u: AuthUser,
    Path((id, page)): Path<(i64, u32)>,
    Query(p): Query<Params>,
) -> ApiResult<Response> {
    let f = file(&st, &u, id).await?;
    let corners = match p.get1("corners") {
        Some(s) => {
            let v: Vec<f32> = s.split(',').filter_map(|n| n.parse().ok()).collect();
            Some(
                corners_of(&json!(v.as_chunks::<2>().0))
                    .ok_or_else(|| ApiError::bad("Invalid corners"))?,
            )
        }
        None => None,
    };
    let how = match p.get1("look") {
        Some(l) => crate::looks::wanted(&json!({"look": l, "smooth": p.flag("smooth")}))?,
        None => None,
    };
    let side = p
        .get1("side")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1400u32)
        .clamp(100, 2000);
    let data = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        // small first: a preview need not straighten all pixels of the page
        let enough = match (how, corners) {
            // but dirt and thin lines must not be lost before it is cleaned up
            (Some(_), _) => side.max(2400),
            (None, Some(_)) => side * 3 / 2,
            (None, None) => side,
        };
        let shrink = |img: &DynamicImage, side| DynamicImage::ImageRgb8(sheet::shrink(img, side));
        let mut out = shrink(&picture(&f, page)?.img, enough);
        if how.is_some_and(|h| h.smooth) {
            let c = corners.unwrap_or(WHOLE);
            out = DynamicImage::ImageRgb8(creases::smooth(&sheet::opaque(&out), &c));
        } else if let Some(c) = &corners {
            out = sheet::cut(&out, c);
        }
        if let Some(h) = how {
            out = clean::at_most(&out, h.look, enough);
        }
        jpeg(&shrink(&out, side), 82)
    })
    .await?
    .map_err(|e| ApiError::bad(format!("Page {page}: {e:#}")))?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        data,
    )
        .into_response())
}

/// `{"pages": [{"page": 1, "corners": [[x, y], …]}]}` cuts pages; `"corners": null` leaves a page whole, which
/// turns a proposal down or undoes a cut. The archive version is made anew in the background if it changes.
pub async fn post(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    let f = file(&st, &u, id).await?;
    u.require("change_document")?;
    documents::require_change(&st, &u, id).await?;
    let list = b["pages"]
        .as_array()
        .filter(|l| !l.is_empty())
        .ok_or_else(|| ApiError::field("pages", "This field is required."))?;
    let mut wanted: Vec<(u32, Option<Corners>)> = vec![];
    for p in list {
        let page = p["page"]
            .as_u64()
            .filter(|n| (1..=f.pages.max(1) as u64).contains(n))
            .ok_or_else(|| ApiError::field("pages", "There is no such page."))?
            as u32;
        let corners = match &p["corners"] {
            Value::Null => None,
            c => Some(
                corners_of(c).ok_or_else(|| ApiError::field("pages", "These are not corners."))?,
            ),
        };
        wanted.push((page, corners.filter(|c| *c != WHOLE)));
    }
    let to_cut: Vec<u32> = wanted
        .iter()
        .filter(|w| w.1.is_some())
        .map(|w| w.0)
        .collect();
    // refuse now what the background task could not do
    tokio::task::spawn_blocking(move || {
        to_cut.iter().try_for_each(|p| {
            picture(&f, *p)
                .map(|_| ())
                .map_err(|e| ApiError::bad(format!("Page {p} cannot be cut: {e:#}")))
        })
    })
    .await??;
    let before = rows(&st.pool, id).await?;
    let mut changed = false;
    for (page, corners) in wanted {
        let old = before.iter().find(|r| r.0 == page);
        let was = old.filter(|r| r.2 == "applied").map(|r| r.1);
        changed |= was != corners;
        match (corners, old) {
            (Some(c), _) => put(&st.pool, id, page, &c, "applied").await?,
            (None, Some(o)) => put(&st.pool, id, page, &o.1, "dismissed").await?,
            (None, None) => {}
        }
    }
    let task = match changed {
        true => Some(ingest::enqueue_recrop(&st, id, Some(u.id)).await?),
        false => None,
    };
    Ok(Json(json!({"task_id": task})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdfgen::PdfPage;
    use lopdf::{Stream, dictionary};

    fn scan(img: image::RgbImage, size: (f32, f32)) -> Document {
        let page = PdfPage {
            img: DynamicImage::ImageRgb8(img),
            jpeg: None,
            words: vec![],
            size_pt: Some(size),
            dpi: 72.0,
        };
        Document::load_mem(&pdfgen::build(&[page], "t").unwrap()).unwrap()
    }
    fn draw(doc: &mut Document, content: &str) -> ObjectId {
        let page = doc.get_pages()[&1];
        let c = doc.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
        doc.get_dictionary_mut(page).unwrap().set("Contents", c);
        page
    }

    #[test]
    fn words_lie_over_the_page_wherever_it_is_and_however_it_is_turned() {
        use crate::pdfgen::tests::{words, write_text};
        // the first letter is 40 pixels from the left and its line ends 126 from the top, at half a point per pixel
        let text = words(&["Hallo"]);
        for (turned, more) in [(0, 0), (90, 0), (180, 0), (270, 0), (0, 1), (90, 3)] {
            let page = PdfPage {
                img: DynamicImage::new_luma8(10, 10),
                jpeg: None,
                words: vec![],
                size_pt: Some((500.0, 700.0)),
                dpi: 72.0,
            };
            let mut doc = Document::load_mem(&pdfgen::build(&[page], "t").unwrap()).unwrap();
            let id = doc.get_pages()[&1];
            write_text(&mut doc, id, "Seite");
            let d = doc.get_dictionary_mut(id).unwrap();
            d.set("MediaBox", vec![0.into(), 0.into(), 600.into(), 800.into()]);
            d.set(
                "CropBox",
                vec![20.into(), 30.into(), 520.into(), 730.into()],
            );
            d.set("Rotate", turned);
            let at = shown_box(&doc, id).unwrap();
            let turns = (turned / 90 + i64::from(more)) % 4;
            let size = if turns % 2 == 1 {
                (1400, 1000)
            } else {
                (1000, 1400)
            };
            let mut glyphs = Glyphs::new(&mut doc);
            lay_over(&mut doc, id, &mut glyphs, &text, size, at, more).unwrap();
            glyphs.finish(&mut doc).unwrap();
            let mut pdf = vec![];
            doc.save_to(&mut pdf).unwrap();

            assert_eq!(i64::from(ingest::pdf_turns(&doc, id)), turns);
            let all = crate::render::letters(&pdf, 0);
            let found: String = all
                .iter()
                .map(|l| l.0)
                .filter(|c| !c.is_whitespace())
                .collect();
            assert_eq!(found, "SeiteHallo", "turned by {turned}");
            let (_, x, y) = all.iter().find(|l| l.0 == 'H').unwrap();
            // the line of a font is a fifth of its size above the lower end
            let (right, down) = (20.0, 63.0 - 0.2 * 13.0);
            let expected = match turns {
                0 => (20.0 + right, 730.0 - down),
                1 => (20.0 + down, 30.0 + right),
                2 => (520.0 - right, 30.0 + down),
                _ => (520.0 - down, 730.0 - right),
            };
            assert!(
                (x - expected.0).abs() < 0.1 && (y - expected.1).abs() < 0.1,
                "turned by {turned}: {x} {y}, not {expected:?}"
            );
        }
    }

    #[test]
    fn scans_are_told_from_pages_of_text() {
        let mut d = scan(image::RgbImage::new(60, 80), (600.0, 800.0));
        let long = "(a line of text that can be read) Tj";
        for (content, want) in [
            ("q 600 0 0 800 0 0 cm /Im0 Do Q", true),
            // an invisible layer, and text under the picture, which it hides
            (
                &*format!("q 600 0 0 800 0 0 cm /Im0 Do Q BT 3 Tr {long} ET"),
                true,
            ),
            (
                &*format!("BT {long} ET q 600 0 0 800 0 0 cm /Im0 Do Q"),
                true,
            ),
            // a letter with a logo, a page with text over a picture, a page without any
            (
                &*format!("q 90 0 0 60 40 700 cm /Im0 Do Q BT {long} ET"),
                false,
            ),
            (
                &*format!("q 600 0 0 800 0 0 cm /Im0 Do Q BT {long} ET"),
                false,
            ),
            // clipped, or reaching over the edge: still a scan, but only a part of the picture is shown
            ("q 0 0 600 400 re W n 600 0 0 800 0 0 cm /Im0 Do Q", true),
            ("0 0 m 9 9 l S", false),
            // strips
            (
                "q 600 0 0 400 0 0 cm /Im0 Do Q q 600 0 0 400 0 400 cm /Im0 Do Q",
                false,
            ),
        ] {
            let page = draw(&mut d, content);
            assert_eq!(is_scan(&d, page), want, "{content}");
        }
    }

    /// What another program cut off is not brought back: such a page is rasterised as it is shown.
    #[test]
    fn what_is_hidden_stays_hidden() {
        let mut d = scan(image::RgbImage::new(60, 80), (600.0, 800.0));
        for (content, whole) in [
            ("q 600 0 0 800 0 0 cm /Im0 Do Q", true),
            (
                "q 0 0 600 800 re W n q 600 0 0 800 0 0 cm /Im0 Do Q Q",
                true,
            ),
            ("q 0 0 600 400 re W* n 600 0 0 800 0 0 cm /Im0 Do Q", false),
            (
                "q 0 0 m 300 0 l 300 800 l h W n 600 0 0 800 0 0 cm /Im0 Do Q",
                false,
            ),
            ("q 0 0 600 400 re W n Q 600 0 0 800 0 0 cm /Im0 Do", true),
            ("q 900 0 0 1200 -100 -100 cm /Im0 Do Q", false),
        ] {
            let page = draw(&mut d, content);
            assert_eq!(Drawn::of(&d, page).unwrap().whole, whole, "{content}");
        }
        let page = draw(&mut d, "q 600 0 0 800 0 0 cm /Im0 Do Q");
        let p = d.get_dictionary_mut(page).unwrap();
        p.set(
            "CropBox",
            vec![100.into(), 0.into(), 400.into(), 800.into()],
        );
        assert!(!Drawn::of(&d, page).unwrap().whole);
        assert_eq!(shown_size(&d, page), Some((300.0, 800.0)));
    }

    #[test]
    fn a_picture_with_a_margin_keeps_its_shape() {
        let mut d = scan(image::RgbImage::new(80, 60), (600.0, 800.0));
        let page = draw(&mut d, "q 560 0 0 420 20 190 cm /Im0 Do Q");
        let s = page_picture(&d, &[], 0, page).unwrap();
        assert_eq!((s.img.width(), s.size_pt), (80, Some((560.0, 420.0))));
        let half = [(0.0, 0.0), (0.5, 0.0), (0.5, 1.0), (0.0, 1.0)];
        let c = cut(&s, &half);
        let (w, h) = c.size_pt.unwrap();
        assert!((w / h - c.img.width() as f32 / c.img.height() as f32).abs() < 0.01);
        assert!(
            (h - 420.0).abs() < 8.0 && (w - 280.0).abs() < 8.0,
            "{w} {h}"
        );
    }

    #[test]
    fn a_replaced_page_is_shown_as_it_is() {
        let mut d = scan(image::RgbImage::new(60, 80), (600.0, 800.0));
        let page = d.get_pages()[&1];
        let parent = d.get_dictionary(page).unwrap().get(b"Parent").unwrap();
        let parent = parent.as_reference().unwrap();
        let p = d.get_dictionary_mut(parent).unwrap();
        p.set("Rotate", 90);
        p.set("CropBox", vec![5.into(), 5.into(), 50.into(), 50.into()]);
        let mut with = scan(image::RgbImage::new(30, 30), (300.0, 300.0));
        let mut b = vec![];
        with.save_to(&mut b).unwrap();
        replace_page(&mut d, page, &b).unwrap();
        d.prune_objects();
        let mut out = vec![];
        d.save_to(&mut out).unwrap();
        let d = Document::load_mem(&out).unwrap();
        let page = d.get_pages()[&1];
        assert_eq!(ingest::pdf_turns(&d, page), 0);
        let s = page_picture(&d, &out, 0, page).unwrap();
        assert_eq!((s.img.width(), s.size_pt), (30, Some((300.0, 300.0))));
    }
}
