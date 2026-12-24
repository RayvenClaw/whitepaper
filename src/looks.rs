//! Cleaning up scanned pages on request (`clean`): which page is to look how, and the API to choose, compare
//! and undo it. As with cuts (`crops`), only the archive version changes.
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
use axum::{
    Json,
    extract::{Path, State},
};
use serde_json::{Value, json};
use std::collections::HashMap;

/// The pages that were cleaned up; all others stay as they are.
pub type Looks = HashMap<u32, Look>;

// ---- what is stored --------------------------------------------------------------------------------------

pub async fn known(pool: &Pool, id: i64) -> Result<Looks> {
    let rows: Vec<(i64, String)> =
        crate::sql::query_as("SELECT page, look FROM page_looks WHERE document_id = ?")
            .bind(id)
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(page, look)| Some((page as u32, Look::from_name(&look)?)))
        .collect())
}

async fn put(pool: &Pool, id: i64, page: u32, look: Option<Look>) -> Result<()> {
    match look {
        Some(l) => crate::sql::query(
            "INSERT OR REPLACE INTO page_looks (document_id, page, look) VALUES (?,?,?)",
        )
        .bind(id)
        .bind(page as i64)
        .bind(l.name()),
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
    for (page, look) in all.into_iter().filter(|(p, _)| !gone.contains(p)) {
        let before = gone.iter().filter(|g| **g < page).count() as u32;
        put(pool, id, page - before, Some(look)).await?;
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
        .map(|(page, look)| json!({"page": page, "look": look.name()}))
        .collect())
}

/// What `export` wrote, as page and look; anything else is left out.
pub fn exported(v: &Value) -> Vec<(i64, &'static str)> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some((
                p["page"].as_i64()?,
                Look::from_name(p["look"].as_str()?)?.name(),
            ))
        })
        .collect()
}

// ---- API -------------------------------------------------------------------------------------------------

/// The look a request asks for; `None` is the page as it was sent.
pub fn wanted(v: &Value) -> ApiResult<Option<Look>> {
    match v {
        Value::Null => Err(ApiError::field("look", "This field is required.")),
        v if v == "original" => Ok(None),
        v => v
            .as_str()
            .and_then(Look::from_name)
            .map(Some)
            .ok_or_else(|| ApiError::field("look", "Must be one of original, color, gray and bw.")),
    }
}

/// Make pages look that way; without `pages`, all that are pictures. The task that does it, if anything changes.
/// `None` if no page is a picture.
pub async fn set(
    st: &AppState,
    u: &AuthUser,
    id: i64,
    look: Option<Look>,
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
        if before.get(&p).copied() != look {
            put(&st.pool, id, p, look).await?;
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

/// `{"look": "bw", "pages": [1, 2]}`; without `pages` every page that is a picture, `"look": "original"` undoes it.
/// The archive version is made anew in the background if it changes.
pub async fn post(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("change_document")?;
    documents::require_change(&st, &u, id).await?;
    let look = wanted(&b["look"])?;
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
    let task = set(&st, &u, id, look, pages).await?.ok_or_else(|| {
        ApiError::bad("No page of this document is a picture, so there is nothing to clean up.")
    })?;
    Ok(Json(json!({"task_id": task})))
}
