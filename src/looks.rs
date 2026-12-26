//! Cleaning up scanned pages on request (`clean`): which page is to look how, and the API to choose, compare
//! and undo it. As with cuts (`crops`), only the archive version changes.
use crate::api::extract::{Json, Path};
use crate::{
    api::documents,
    auth::AuthUser,
    clean::Look,
    crops,
    error::{ApiError, ApiResult},
    ingest,
    sql::Pool,
    state::AppState,
};
use anyhow::Result;
use axum::extract::State;
use serde_json::{Value, json};
use std::collections::HashMap;

/// The pages that were cleaned up; all others stay as they are.
pub type Looks = HashMap<u32, Cleaned>;

/// What somebody chose for a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cleaned {
    pub look: Look,
    /// Its creases are taken out first: bent edges and lines become straight, the shadows of folds go.
    pub smooth: bool,
}

// ---- what is stored --------------------------------------------------------------------------------------

pub async fn known(pool: &Pool, id: i64) -> Result<Looks> {
    let rows: Vec<(i64, String, bool)> =
        crate::sql::query_as("SELECT page, look, smooth FROM page_looks WHERE document_id = ?")
            .bind(id)
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(page, look, smooth)| {
            let look = Look::from_name(&look)?;
            Some((page as u32, Cleaned { look, smooth }))
        })
        .collect())
}

async fn put(pool: &Pool, id: i64, page: u32, how: Option<Cleaned>) -> Result<()> {
    match how {
        Some(c) => crate::sql::query(
            "INSERT OR REPLACE INTO page_looks (document_id, page, look, smooth) VALUES (?,?,?,?)",
        )
        .bind(id)
        .bind(page as i64)
        .bind(c.look.name())
        .bind(c.smooth),
        None => crate::sql::query("DELETE FROM page_looks WHERE document_id = ? AND page = ?")
            .bind(id)
            .bind(page as i64),
    }
    .execute(pool)
    .await?;
    Ok(())
}

/// Pages of the original were deleted: the others move up.
pub async fn pages_deleted(pool: &Pool, id: i64, gone: &[u32]) -> Result<()> {
    let all = known(pool, id).await?;
    forget(pool, id).await?;
    let gone: std::collections::HashSet<u32> = gone.iter().copied().collect();
    for (page, how) in all.into_iter().filter(|(p, _)| !gone.contains(p)) {
        let before = gone.iter().filter(|g| **g < page).count() as u32;
        put(pool, id, page - before, Some(how)).await?;
    }
    Ok(())
}

/// The original was replaced by what the archive version showed.
pub async fn forget(pool: &Pool, id: i64) -> Result<()> {
    crate::sql::query("DELETE FROM page_looks WHERE document_id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// For the API and for `whitepaper export`, in the form `import` takes.
pub async fn export(pool: &Pool, id: i64) -> Result<Value> {
    let mut all: Vec<_> = known(pool, id).await?.into_iter().collect();
    all.sort_unstable_by_key(|(page, _)| *page);
    Ok(all
        .into_iter()
        .map(|(page, c)| json!({"page": page, "look": c.look.name(), "smooth": c.smooth}))
        .collect())
}

/// What `export` wrote, as page, look and whether its creases go; anything else is left out.
pub fn exported(v: &Value) -> Vec<(i64, &'static str, bool)> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some((
                p["page"].as_i64()?,
                Look::from_name(p["look"].as_str()?)?.name(),
                // an older export says nothing about it
                p["smooth"] == true,
            ))
        })
        .collect()
}

// ---- API -------------------------------------------------------------------------------------------------

/// What a request asks for with `look` and `smooth`; `None` is the page as it was sent.
pub fn wanted(v: &Value) -> ApiResult<Option<Cleaned>> {
    let smooth = match &v["smooth"] {
        Value::Null => false,
        v => v
            .as_bool()
            .ok_or_else(|| ApiError::field("smooth", "Must be true or false."))?,
    };
    match &v["look"] {
        Value::Null => Err(ApiError::field("look", "This field is required.")),
        v if v == "original" && smooth => Err(ApiError::field(
            "smooth",
            "A page as it was sent keeps its creases. Choose color, gray or bw.",
        )),
        v if v == "original" => Ok(None),
        v => match v.as_str().and_then(Look::from_name) {
            Some(look) => Ok(Some(Cleaned { look, smooth })),
            None => Err(ApiError::field(
                "look",
                "Must be one of original, color, gray and bw.",
            )),
        },
    }
}

/// Make pages look that way; without `pages`, all that are pictures. The task that does it, if anything changes.
/// `None` if no page is a picture.
pub async fn set(
    st: &AppState,
    u: &AuthUser,
    id: i64,
    how: Option<Cleaned>,
    pages: Option<Vec<u32>>,
) -> ApiResult<Option<Option<String>>> {
    let f = crops::file(st, u, id).await?;
    let pictures = tokio::task::spawn_blocking(move || crops::pictures(&f)).await??;
    let pages = match pages {
        Some(l) => {
            if let Some(p) = l.iter().find(|p| !pictures.contains(p)) {
                return Err(ApiError::bad(format!(
                    "Page {p} is not a picture, so there is nothing to clean up."
                )));
            }
            l
        }
        None => pictures,
    };
    if pages.is_empty() {
        return Ok(None);
    }
    let before = known(&st.pool, id).await?;
    let mut changed = false;
    for p in pages {
        if before.get(&p).copied() != how {
            put(&st.pool, id, p, how).await?;
            changed = true;
        }
    }
    Ok(Some(match changed {
        true => Some(ingest::enqueue_recrop(st, id, Some(u.id)).await?),
        false => None,
    }))
}

pub async fn get(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let f = crops::file(&st, &u, id).await?;
    let count = f.pages;
    let pictures = tokio::task::spawn_blocking(move || crops::pictures(&f))
        .await?
        // a damaged file has none
        .unwrap_or_default();
    Ok(Json(
        json!({"page_count": count, "pictures": pictures, "pages": export(&st.pool, id).await?}),
    ))
}

/// `{"look": "bw", "smooth": true, "pages": [1, 2]}`; without `smooth` creases stay, without `pages` it is every page
/// that is a picture, `"look": "original"` undoes it.
/// The archive version is made anew in the background if it changes.
pub async fn post(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("change_document")?;
    documents::require_change(&st, &u, id).await?;
    let how = wanted(&b)?;
    let pages = match &b["pages"] {
        Value::Null => None,
        v => Some(
            v.as_array()
                .filter(|l| !l.is_empty())
                .and_then(|l| {
                    l.iter()
                        .map(|p| p.as_u64().and_then(|p| u32::try_from(p).ok()))
                        .collect::<Option<Vec<u32>>>()
                })
                .ok_or_else(|| ApiError::field("pages", "Must be a list of page numbers."))?,
        ),
    };
    let task = set(&st, &u, id, how, pages).await?.ok_or_else(|| {
        ApiError::bad("No page of this document is a picture, so there is nothing to clean up.")
    })?;
    Ok(Json(json!({"task_id": task})))
}
