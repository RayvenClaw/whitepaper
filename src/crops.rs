//! Cutting pages to the paper: which part of a page's picture is kept, the picture a PDF page consists of,
//! and the API to accept, change or undo a proposal (found by `sheet`).
//!
//! Only the archive version is cut. The original stays as it was sent, so everything here can be undone.
use crate::{
    api::{documents, util::*},
    auth::AuthUser,
    error::{ApiError, ApiResult},
    ingest::{self, Src},
    sheet::{self, Corners, WHOLE},
    sql::Pool,
    state::AppState,
};
use anyhow::{Context, Result, anyhow, bail};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
};
use image::{DynamicImage, codecs::jpeg::JpegEncoder};
use lopdf::{Dictionary, Document, Object, ObjectId, content::Content};
use serde_json::{Value, json};
use std::collections::HashMap;

// ---- what is stored --------------------------------------------------------------------------------------

/// Pages somebody has decided on, or was asked about: `Some` is cut that way, `None` stays as it is.
pub type Known = HashMap<u32, Option<Corners>>;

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
    /// Its size in points, and whether it stands upright.
    size: (f32, f32),
    upright: bool,
    /// Contents placed on the page, each of which may place others.
    forms: usize,
    /// Bytes of text that can be seen, i.e. not the invisible layer of a scan.
    text: usize,
}

type Matrix = [f32; 6];
/// A few kilobytes can unpack to gigabytes: no page draws more than this.
const MAX_CONTENT: usize = 64 << 20;
const MAX_FORMS: usize = 500;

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
        let (w, h) = ingest::pdf_mediabox(doc, page).ok_or_else(|| anyhow!("page has no size"))?;
        let (direct, ids) = doc.get_page_resources(page)?;
        let res: Vec<&Dictionary> = direct
            .into_iter()
            .chain(ids.iter().filter_map(|i| doc.get_dictionary(*i).ok()))
            .collect();
        let mut out = Drawn::default();
        let start = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        out.walk(
            doc,
            &doc.get_page_content_with_limit(page, MAX_CONTENT)?,
            &res,
            start,
            w * h,
            0,
        );
        Ok(out)
    }

    fn image(&mut self, m: Matrix, page_area: f32, id: Option<ObjectId>) {
        self.size = (m[0].hypot(m[1]), m[2].hypot(m[3]));
        self.upright =
            m[1].abs() + m[2].abs() < 0.01 * (m[0].abs() + m[3].abs()) && m[0] > 0.0 && m[3] > 0.0;
        if self.size.0 * self.size.1 >= 0.9 * page_area {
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
        start: Matrix,
        page_area: f32,
        depth: u8,
    ) {
        let Ok(content) = Content::decode(content) else {
            return;
        };
        // transformation and text rendering mode, which `q` keeps and `Q` brings back
        let mut now = (start, 0i64);
        let mut kept = vec![];
        for op in &content.operations {
            match op.operator.as_str() {
                "q" => kept.push(now),
                "Q" => now = kept.pop().unwrap_or(now),
                "cm" => {
                    if let Some(m) = matrix(&op.operands) {
                        now.0 = times(m, now.0);
                    }
                }
                "Tr" => {
                    now.1 = op
                        .operands
                        .first()
                        .and_then(|o| o.as_i64().ok())
                        .unwrap_or(0)
                }
                "Tj" | "TJ" | "'" | "\"" if now.1 != 3 && now.1 != 7 => {
                    self.text += op.operands.iter().map(text_len).sum::<usize>();
                }
                "BI" => self.image(now.0, page_area, None),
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
                        Ok(b"Image") => self.image(now.0, page_area, (depth == 0).then_some(id)),
                        Ok(b"Form") if depth < 4 && self.forms < MAX_FORMS => {
                            self.forms += 1;
                            let own = s
                                .dict
                                .get(b"Matrix")
                                .and_then(|m| m.as_array())
                                .ok()
                                .and_then(|m| matrix(m));
                            let m = own.map_or(now.0, |m| times(m, now.0));
                            let inner = dict_in(doc, &s.dict, b"Resources");
                            let res = inner.map_or(res.to_vec(), |r| vec![r]);
                            if let Ok(c) = s.get_plain_content_with_limit(MAX_CONTENT / 8) {
                                self.walk(doc, &c, &res, m, page_area, depth + 1);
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

fn text_len(o: &Object) -> usize {
    match o {
        Object::String(s, _) => s.len(),
        Object::Array(a) => a.iter().map(text_len).sum(),
        _ => 0,
    }
}

/// Is the page one big picture, so that looking for the paper in it makes sense? Reads no pixels.
pub fn is_scan(doc: &Document, page: ObjectId) -> bool {
    let (Ok(d), Some((w, h))) = (Drawn::of(doc, page), ingest::pdf_mediabox(doc, page)) else {
        return false;
    };
    d.images == 1 && d.text == 0 && d.size.0 * d.size.1 >= 0.3 * w * h
}

/// A page that is a scan or a photo as one picture. Corners refer to it. Fails for pages of text: they
/// would lose their text.
pub fn page_picture(doc: &Document, bytes: &[u8], idx: usize, page: ObjectId) -> Result<Src> {
    let d = Drawn::of(doc, page)?;
    if d.text >= 20 {
        bail!("the page is text, not a picture");
    }
    let shown = ingest::pdf_page_size(doc, page).ok_or_else(|| anyhow!("page has no size"))?;
    if is_scan(doc, page) && d.upright {
        let turned = ingest::pdf_turns(doc, page) % 2 == 1;
        let (w, h) = if turned { (d.size.1, d.size.0) } else { d.size };
        if let Ok(mut s) = ingest::pdf_page_image(doc, page, d.id) {
            // a picture with a margin around it, or of another shape than the page: the margin is no part of it
            if w * h < 0.97 * shown.0 * shown.1 {
                s.size_pt = Some((w, h));
            }
            return Ok(s);
        }
    }
    let img = crate::render::render_page(bytes, idx as i32, 2480).context("rasterising failed")?;
    Ok(Src {
        img,
        jpeg: None,
        size_pt: Some(shown),
    })
}

/// The part of a page that is kept. Its size on paper stays what it was.
pub fn cut(s: &Src, c: &Corners) -> Result<Src> {
    let img = sheet::cut(&s.img, c);
    let size_pt = s.size_pt.map(|(w, h)| {
        let k = (w / s.img.width() as f32).min(h / s.img.height() as f32);
        (img.width() as f32 * k, img.height() as f32 * k)
    });
    let jpeg = match img.color().has_color() {
        true => Some(jpeg(&img, 90)?),
        false => None,
    };
    Ok(Src { img, jpeg, size_pt })
}

fn jpeg(img: &DynamicImage, quality: u8) -> Result<Vec<u8>> {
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

struct File {
    mime: String,
    path: std::path::PathBuf,
    pages: i64,
}

async fn file(st: &AppState, u: &AuthUser, id: i64) -> ApiResult<File> {
    u.require("view_document")?;
    let r = documents::load_row(st, u, id, false).await?;
    Ok(File {
        mime: r.get("mime_type"),
        path: st.cfg.originals_dir().join(r.get::<String, _>("filename")),
        pages: r.get::<Option<i64>, _>("page_count").unwrap_or(0),
    })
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
        let mut all = ingest::decode_pages(&bytes, &f.mime)?;
        if idx >= all.len() {
            bail!("no such page");
        }
        Ok(all.swap_remove(idx))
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

/// A page before cutting, or with `corners` (eight numbers) what cutting it that way gives.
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
    let side = p
        .get1("side")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1400u32)
        .clamp(100, 2000);
    let data = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        // small first: a preview need not straighten all pixels of the page
        let small = DynamicImage::ImageRgb8(sheet::shrink(
            &picture(&f, page)?.img,
            if corners.is_some() {
                side * 3 / 2
            } else {
                side
            },
        ));
        let out = match &corners {
            Some(c) => DynamicImage::ImageRgb8(sheet::shrink(&sheet::cut(&small, c), side)),
            None => small,
        };
        jpeg(&out, 82)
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
    use crate::pdfgen::{self, PdfPage};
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

    #[test]
    fn a_picture_with_a_margin_keeps_its_shape() {
        let mut d = scan(image::RgbImage::new(80, 60), (600.0, 800.0));
        let page = draw(&mut d, "q 560 0 0 420 20 190 cm /Im0 Do Q");
        let s = page_picture(&d, &[], 0, page).unwrap();
        assert_eq!((s.img.width(), s.size_pt), (80, Some((560.0, 420.0))));
        let half = [(0.0, 0.0), (0.5, 0.0), (0.5, 1.0), (0.0, 1.0)];
        let c = cut(&s, &half).unwrap();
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
