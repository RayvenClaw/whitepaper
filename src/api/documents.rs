use super::{ApiVersion, docs_query, util::*};
use crate::api::extract::{Json, Path};
use crate::sql::Row;
use crate::{
    auth::AuthUser,
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{
    Extension,
    extract::{Query, Request, State},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

pub fn date_out(date: &str, ver: u32) -> Value {
    let d: String = date.chars().take(10).collect();
    if ver >= 9 {
        Value::String(d)
    } else {
        Value::String(format!("{d}T00:00:00Z"))
    }
}

pub fn parse_cf_value(data_type: &str, raw: &Option<String>) -> Value {
    let Some(raw) = raw else { return Value::Null };
    let v: Value = serde_json::from_str(raw).unwrap_or(Value::Null);
    match data_type {
        "monetary" | "string" | "url" | "date" | "longtext" | "select"
            if v.is_number() && data_type != "select" =>
        {
            Value::String(v.to_string())
        }
        _ => v,
    }
}

/// Build the JSON for a page of document rows (batching tag/note/custom-field lookups).
pub async fn docs_to_json(
    st: &AppState,
    u: &AuthUser,
    rows: &[Row],
    ver: u32,
    full_perms: bool,
    hits: &HashMap<i64, Value>,
    detail: bool,
) -> ApiResult<Vec<Value>> {
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let ids: Vec<i64> = rows.iter().map(|r| r.get("id")).collect();
    let list = id_list(&ids);
    let mut tags: HashMap<i64, Vec<i64>> = HashMap::new();
    for r in crate::sql::query(format!(
        "SELECT document_id, tag_id FROM document_tags WHERE document_id {IN_IDS} ORDER BY tag_id"
    ))
    .bind(&list)
    .fetch_all(&st.pool)
    .await?
    {
        tags.entry(r.get(0)).or_default().push(r.get(1));
    }
    let mut notes: HashMap<i64, Vec<Value>> = HashMap::new();
    let nrows = crate::sql::query(format!("SELECT n.id, n.document_id, n.note, n.format, n.created, u.id AS user_id, u.username, u.first_name, u.last_name FROM notes n LEFT JOIN users u ON u.id = n.user_id WHERE n.document_id {IN_IDS} ORDER BY n.created DESC")).bind(&list).fetch_all(&st.pool).await?;
    for r in nrows {
        let uj = match r.get::<Option<i64>, _>("user_id") {
            Some(id) => {
                json!({"id": id, "username": r.get::<String,_>("username"), "first_name": r.get::<String,_>("first_name"), "last_name": r.get::<String,_>("last_name")})
            }
            None => Value::Null,
        };
        notes.entry(r.get("document_id")).or_default().push(json!({"id": r.get::<i64,_>("id"), "note": r.get::<String,_>("note"), "format": r.get::<String,_>("format"), "created": r.get::<String,_>("created"), "user": uj}));
    }
    let mut cfs: HashMap<i64, Vec<Value>> = HashMap::new();
    let crow = crate::sql::query(format!("SELECT i.document_id, i.field_id, i.value, f.data_type FROM custom_field_instances i JOIN custom_fields f ON f.id = i.field_id WHERE i.document_id {IN_IDS} ORDER BY i.id")).bind(&list).fetch_all(&st.pool).await?;
    for r in crow {
        let raw: Option<String> = r.get("value");
        cfs.entry(r.get("document_id")).or_default().push(json!({"value": parse_cf_value(&r.get::<String,_>("data_type"), &raw), "field": r.get::<i64,_>("field_id")}));
    }
    let shared: std::collections::HashSet<i64> = crate::sql::scalar::<i64>(format!("SELECT DISTINCT object_id FROM object_perms WHERE object_type='document' AND object_id {IN_IDS}")).bind(&list).fetch_all(&st.pool).await?.into_iter().collect();
    let changeable: std::collections::HashSet<i64> = match u.is_superuser {
        true => ids.iter().copied().collect(),
        false => crate::sql::scalar::<i64>(format!(
            "SELECT d.id FROM documents d WHERE d.id {IN_IDS} AND {}",
            u.changeable("document", "d")
        ))
        .bind(&list)
        .fetch_all(&st.pool)
        .await?
        .into_iter()
        .collect(),
    };
    let senders: Vec<i64> = rows
        .iter()
        .filter_map(|r| r.get("correspondent_id"))
        .collect();
    let senders: HashMap<i64, String> = crate::sql::query_as::<(i64, String)>(format!(
        "SELECT id, name FROM correspondents WHERE id {IN_IDS}"
    ))
    .bind(id_list(&senders))
    .fetch_all(&st.pool)
    .await?
    .into_iter()
    .collect();
    let mut out = vec![];
    for r in rows {
        let id: i64 = r.get("id");
        let owner: Option<i64> = r.get("owner_id");
        let created: String = r.get("created");
        let mut m = Map::new();
        m.insert("id".into(), id.into());
        m.insert("correspondent".into(), row_i(r, "correspondent_id"));
        m.insert("document_type".into(), row_i(r, "document_type_id"));
        m.insert("storage_path".into(), row_i(r, "storage_path_id"));
        m.insert("title".into(), row_str(r, "title"));
        m.insert("content".into(), row_str(r, "content"));
        m.insert("tags".into(), tags.remove(&id).unwrap_or_default().into());
        m.insert("created".into(), date_out(&created, ver));
        m.insert(
            "created_date".into(),
            Value::String(created.chars().take(10).collect()),
        );
        m.insert("modified".into(), row_str(r, "modified"));
        m.insert("added".into(), row_str(r, "added"));
        m.insert("deleted_at".into(), row_str(r, "deleted_at"));
        m.insert(
            "archive_serial_number".into(),
            row_i(r, "archive_serial_number"),
        );
        m.insert("original_file_name".into(), row_str(r, "original_filename"));
        m.insert(
            "archived_file_name".into(),
            r.get::<Option<String>, _>("archive_filename")
                .map(|_| {
                    let who = r.get::<Option<i64>, _>("correspondent_id");
                    let who = who.and_then(|c| senders.get(&c)).map(String::as_str);
                    let title: String = r.get("title");
                    crate::files::public_name(&created, who, &title, ".pdf")
                })
                .into(),
        );
        m.insert("owner".into(), owner.into());
        m.insert("user_can_change".into(), changeable.contains(&id).into());
        m.insert(
            "is_shared_by_requester".into(),
            (owner == Some(u.id) && shared.contains(&id)).into(),
        );
        m.insert("notes".into(), notes.remove(&id).unwrap_or_default().into());
        m.insert(
            "custom_fields".into(),
            cfs.remove(&id).unwrap_or_default().into(),
        );
        m.insert("page_count".into(), row_i(r, "page_count"));
        m.insert("mime_type".into(), row_str(r, "mime_type"));
        // paperless-ngx 3.x: duplicates (retrieve only) and file versions (a single root version here)
        let dups = if detail {
            let rows = crate::sql::query(format!(
                "SELECT d.id, d.title, d.deleted_at FROM documents d WHERE d.checksum = ? AND d.id != ? AND {}",
                u.visible("document", "d")
            ))
            .bind(r.get::<String, _>("checksum"))
            .bind(id)
            .fetch_all(&st.pool)
            .await?;
            rows.iter()
                .map(|d| json!({"id": d.get::<i64, _>("id"), "title": d.get::<String, _>("title"), "deleted_at": d.get::<Option<String>, _>("deleted_at")}))
                .collect()
        } else {
            vec![]
        };
        m.insert("duplicate_documents".into(), dups.into());
        m.insert("root_document".into(), Value::Null);
        m.insert("versions".into(), json!([{"id": id, "added": row_str(r, "added"), "version_label": Value::Null, "checksum": row_str(r, "checksum"), "is_root": true}]));
        if full_perms {
            m.insert(
                "permissions".into(),
                perms_json(&st.pool, "document", id).await?,
            );
        }
        if let Some(h) = hits.get(&id) {
            m.insert("__search_hit__".into(), h.clone());
        }
        out.push(Value::Object(m));
    }
    Ok(out)
}

pub async fn list(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    h: HeaderMap,
    uri: Uri,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_document")?;
    let mut dq = docs_query::build(&u, &p);
    let pg = page_params(&p);
    let mut join = String::new();
    let mut join_binds: Vec<Bind> = vec![];
    if let Some(id) = dq.more_like {
        // the words of a document say what is in it: only for one the user may see
        let visible = load_row(&st, &u, id, false).await.is_ok();
        let terms = match visible {
            true => crate::search::more_like_terms(&st.pool, id).await?,
            false => None,
        };
        if let Some(q) = terms {
            dq.fts = Some(q);
            dq.qb.push("d.id != ?", vec![Bind::Int(id)]);
        } else {
            dq.qb.push("1=0", vec![]);
            // without a search there is no score to sort by
            dq.order = "d.id".into();
        }
    }
    if let Some(q) = &dq.fts {
        join = " JOIN (SELECT rowid AS rid, bm25(documents_fts, 10.0, 1.0, 4.0, 3.0, 3.0, 2.0, 1.0) AS score FROM documents_fts WHERE documents_fts MATCH ?) s ON s.rid = d.id".into();
        join_binds.push(Bind::Text(q.clone()));
    }
    let where_sql = dq.qb.where_sql();
    let mut binds = join_binds;
    binds.extend(dq.qb.binds.clone());
    // `all` is deprecated in API v10; building it for huge result sets dominates the request time, so v10
    // omits it above ALL_LIMIT results (see compat-exceptions.md). Older versions always get it.
    const ALL_LIMIT: i64 = 10_000;
    let mut ids: Vec<i64>;
    let mut scores: HashMap<i64, f64> = HashMap::new();
    let (count, short);
    if dq.fts.is_some() {
        // a search has to go through all it finds in any case, and that is the slow part: once is enough
        let sql = format!(
            "SELECT d.id, s.score FROM documents d{join}{where_sql} ORDER BY {}",
            dq.order
        );
        let rows = bind_all(crate::sql::query(sql), &binds)
            .fetch_all(&st.pool)
            .await?;
        ids = rows.iter().map(|r| r.get(0)).collect();
        for r in rows.iter().skip(pg.skip() as usize).take(pg.size as usize) {
            scores.insert(r.get(0), r.get(1));
        }
        count = ids.len() as i64;
        short = false;
    } else {
        count = bind_scalar(
            crate::sql::scalar::<i64>(format!("SELECT count(*) FROM documents d{where_sql}")),
            &binds,
        )
        .fetch_one(&st.pool)
        .await?;
        short = ver.0 >= 10 && count > ALL_LIMIT;
        let mut sorted = format!(
            "SELECT d.id FROM documents d{where_sql} ORDER BY {}",
            dq.order
        );
        if short {
            sorted.push_str(&format!(" LIMIT {} OFFSET {}", pg.size, pg.skip()));
        }
        ids = bind_scalar(crate::sql::scalar(sorted), &binds)
            .fetch_all(&st.pool)
            .await?;
    }
    let mut all = vec![];
    if !short {
        let page = ids.iter().skip(pg.skip() as usize).take(pg.size as usize);
        let page = page.copied().collect();
        all = std::mem::replace(&mut ids, page);
        if ver.0 >= 10 && count > ALL_LIMIT {
            all.clear();
        }
    }
    // sorting only the ids and then reading the documents of this page is many times faster than sorting whole
    // documents with their text
    let fields: Option<Vec<&str>> = p
        .get1("fields")
        .map(|f| f.split(',').map(str::trim).collect());
    let text = match &fields {
        Some(f) if !f.contains(&"content") => Text::None,
        _ if p.flag("truncate_content") => Text::Start,
        _ => Text::All,
    };
    let rows = rows_in_order(&st, &ids, text).await?;
    let mut hits = HashMap::new();
    if let (Some(q), false) = (&dq.fts, rows.is_empty()) {
        // the + has SQLite look up the words once, not anew for each document
        let sql = format!(
            "SELECT rowid, snippet(documents_fts, 1, '<span class=\"match\">', '</span>', ' ... ', 12) AS hl FROM documents_fts WHERE documents_fts MATCH ? AND +rowid {IN_IDS}"
        );
        let mut found: HashMap<i64, String> = HashMap::new();
        for r in crate::sql::query(&sql)
            .bind(q.as_str())
            .bind(id_list(&ids))
            .fetch_all(&st.pool)
            .await?
        {
            found.insert(r.get(0), r.get(1));
        }
        for (rank, id) in (pg.skip() + 1..).zip(&ids) {
            if let (Some(hl), Some(score)) = (found.remove(id), scores.get(id)) {
                hits.insert(
                    *id,
                    json!({"score": -score, "highlights": hl, "note_highlights": Value::Null, "rank": rank}),
                );
            }
        }
    }
    let mut results =
        docs_to_json(&st, &u, &rows, ver.0, p.flag("full_perms"), &hits, false).await?;
    if let Some(keep) = fields {
        for r in &mut results {
            if let Some(o) = r.as_object_mut() {
                o.retain(|k, _| keep.contains(&k.as_str()) || k == "__search_hit__");
            }
        }
    }
    let mut env = envelope(&h, &uri, &pg, count, all, results)?;
    if dq.fts.is_some() {
        env["corrected_query"] = Value::Null;
    }
    if p.flag("include_selection_data") {
        let ids: Vec<i64> = env["all"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
            .unwrap_or_default();
        env["selection_data"] = selection_json(&st, &ids).await?;
    }
    Ok(Json(env))
}

/// How much of the text of documents is wanted: it is far larger than all the rest.
pub enum Text {
    All,
    Start,
    None,
}

/// The documents with these ids, in the order of the ids.
pub async fn rows_in_order(st: &AppState, ids: &[i64], text: Text) -> ApiResult<Vec<Row>> {
    let content = match text {
        Text::All => "content",
        Text::Start => "substr(content, 1, 100) AS content",
        Text::None => "'' AS content",
    };
    let rows = crate::sql::query(format!("SELECT id, title, {content}, mime_type, checksum, created, modified, added, archive_filename, original_filename, archive_serial_number, correspondent_id, document_type_id, storage_path_id, owner_id, page_count, deleted_at FROM documents WHERE id {IN_IDS}"))
        .bind(id_list(ids))
        .fetch_all(&st.pool)
        .await?;
    let mut by_id: HashMap<i64, Row> = rows.into_iter().map(|r| (r.get("id"), r)).collect();
    Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
}

pub async fn load_row(
    st: &AppState,
    u: &AuthUser,
    id: i64,
    include_deleted: bool,
) -> ApiResult<Row> {
    let del = if include_deleted {
        ""
    } else {
        " AND d.deleted_at IS NULL"
    };
    crate::sql::query(format!(
        "SELECT d.* FROM documents d WHERE d.id = ? AND {}{del}",
        u.visible("document", "d")
    ))
    .bind(id)
    .fetch_optional(&st.pool)
    .await?
    .ok_or_else(ApiError::not_found)
}

pub async fn require_change(st: &AppState, u: &AuthUser, id: i64) -> ApiResult<()> {
    let r = load_row(st, u, id, false).await?;
    let owner: Option<i64> = r.get("owner_id");
    let ok = u.is_superuser
        || owner.is_none()
        || owner == Some(u.id)
        || crate::sql::scalar::<i64>(&format!(
            "SELECT count(*) FROM documents d WHERE d.id = ? AND {}",
            u.changeable("document", "d")
        ))
        .bind(id)
        .fetch_one(&st.pool)
        .await?
            > 0;
    if ok {
        Ok(())
    } else {
        Err(ApiError::forbidden())
    }
}

pub async fn get(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    Path(id): Path<i64>,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_document")?;
    let r = load_row(&st, &u, id, false).await?;
    let mut v = docs_to_json(
        &st,
        &u,
        &[r],
        ver.0,
        p.flag("full_perms"),
        &HashMap::new(),
        true,
    )
    .await?;
    Ok(Json(v.remove(0)))
}

pub async fn patch(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    Path(id): Path<i64>,
    phone: Option<Extension<crate::phone::PhoneKey>>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    let hands_over = b.get("owner").is_some() || b.get("set_permissions").is_some();
    crate::phone::only_inside(&phone, hands_over)?;
    update(st, u, ver, id, b, true).await
}
pub async fn put(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    Path(id): Path<i64>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    update(st, u, ver, id, b, false).await
}

async fn fk_exists(st: &AppState, table: &str, id: i64) -> ApiResult<bool> {
    Ok(
        crate::sql::scalar::<i64>(&format!("SELECT count(*) FROM {table} WHERE id = ?"))
            .bind(id)
            .fetch_one(&st.pool)
            .await?
            > 0,
    )
}

async fn update(
    st: AppState,
    u: AuthUser,
    ver: ApiVersion,
    id: i64,
    b: Value,
    _partial: bool,
) -> ApiResult<Json<Value>> {
    u.require("change_document")?;
    require_change(&st, &u, id).await?;
    let o = obj(&b)?;
    guard_sharing(&st.pool, &u, "document", "documents", id, &b).await?;
    check_perms(&st.pool, o.get("set_permissions")).await?;
    let owner = match o.get("owner") {
        Some(v) => Some(owner_in(&st.pool, v).await?),
        None => None,
    };
    let had: Vec<i64> =
        crate::sql::scalar("SELECT tag_id FROM document_tags WHERE document_id = ?")
            .bind(id)
            .fetch_all(&st.pool)
            .await?;
    let checked = flag_in("remove_inbox_tags", &b["remove_inbox_tags"])? == Some(true);
    let mut tx = st.pool.begin().await?;
    if let Some(v) = o.get("title") {
        let title: String = text_in("title", v)?.chars().take(128).collect();
        crate::sql::query("UPDATE documents SET title = ? WHERE id = ?")
            .bind(title)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(v) = o.get("content") {
        crate::sql::query("UPDATE documents SET content = ? WHERE id = ?")
            .bind(text_in("content", v)?)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    for (key, col, table) in [
        ("correspondent", "correspondent_id", "correspondents"),
        ("document_type", "document_type_id", "document_types"),
        ("storage_path", "storage_path_id", "storage_paths"),
    ] {
        if let Some(v) = o.get(key) {
            let val = if v.is_null() {
                None
            } else {
                let n = v
                    .as_i64()
                    .ok_or_else(|| ApiError::field(key, "Incorrect type. Expected pk value."))?;
                if !fk_exists(&st, table, n).await? {
                    return Err(ApiError::field(
                        key,
                        &format!("Invalid pk \"{n}\" - object does not exist."),
                    ));
                }
                Some(n)
            };
            crate::sql::query(format!("UPDATE documents SET {col} = ? WHERE id = ?"))
                .bind(val)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    if let Some(v) = o.get("created").or_else(|| o.get("created_date"))
        && !v.is_null()
    {
        let d: String = v.as_str().unwrap_or_default().chars().take(10).collect();
        if chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").is_err() {
            return Err(ApiError::field("created", "Datetime has wrong format."));
        }
        crate::sql::query("UPDATE documents SET created = ? WHERE id = ?")
            .bind(d)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(v) = o.get("archive_serial_number") {
        let asn = if v.is_null() {
            None
        } else {
            let wrong = |why| ApiError::field("archive_serial_number", why);
            let n = v
                .as_i64()
                .ok_or_else(|| wrong("A valid integer is required."))?;
            if !(0..=0xffff_ffff).contains(&n) {
                return Err(wrong("Ensure this value is between 0 and 4294967295."));
            }
            Some(n)
        };
        if let Some(a) = asn {
            let dup: i64 = crate::sql::scalar(
                "SELECT count(*) FROM documents WHERE archive_serial_number = ? AND id != ?",
            )
            .bind(a)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if dup > 0 {
                return Err(ApiError::field(
                    "archive_serial_number",
                    "Document with this Archive Serial Number already exists.",
                ));
            }
        }
        crate::sql::query("UPDATE documents SET archive_serial_number = ? WHERE id = ?")
            .bind(asn)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(v) = o.get("tags") {
        let tags = ids_in("tags", v)?;
        for t in &tags {
            if !fk_exists(&st, "tags", *t).await? {
                return Err(ApiError::field(
                    "tags",
                    &format!("Invalid pk \"{t}\" - object does not exist."),
                ));
            }
        }
        crate::sql::query("DELETE FROM document_tags WHERE document_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for t in tags {
            crate::sql::query(
                "INSERT OR IGNORE INTO document_tags (document_id, tag_id) VALUES (?,?)",
            )
            .bind(id)
            .bind(t)
            .execute(&mut *tx)
            .await?;
        }
    }
    if checked {
        // one that is only being added is meant to stay
        crate::sql::query(format!("DELETE FROM document_tags WHERE document_id = ? AND tag_id {IN_IDS} AND tag_id IN (SELECT id FROM tags WHERE is_inbox_tag = 1)"))
            .bind(id)
            .bind(id_list(&had))
            .execute(&mut *tx)
            .await?;
    }
    if let Some(v) = o.get("custom_fields") {
        let arr = v
            .as_array()
            .ok_or_else(|| ApiError::field("custom_fields", "Expected a list of items."))?;
        crate::sql::query("DELETE FROM custom_field_instances WHERE document_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for (idx, e) in arr.iter().enumerate() {
            let fid = id_in("custom_fields", &e["field"])?
                .ok_or_else(|| ApiError::field("custom_fields", "field is required"))?;
            let ft: Option<String> =
                crate::sql::scalar("SELECT data_type FROM custom_fields WHERE id = ?")
                    .bind(fid)
                    .fetch_optional(&mut *tx)
                    .await?;
            let ft = ft.ok_or_else(|| {
                ApiError::field(
                    "custom_fields",
                    &format!("Invalid pk \"{fid}\" - object does not exist."),
                )
            })?;
            let val = e.get("value").cloned().unwrap_or(Value::Null);
            if let Err(msg) = cf_error(&ft, &val) {
                return Err(ApiError::Fields(
                    json!({"custom_fields": {idx.to_string(): {"non_field_errors": [msg]}}}),
                ));
            }
            crate::sql::query(
                "INSERT INTO custom_field_instances (document_id, field_id, value) VALUES (?,?,?)",
            )
            .bind(id)
            .bind(fid)
            .bind(serde_json::to_string(&val)?)
            .execute(&mut *tx)
            .await?;
        }
    }
    if let Some(owner) = owner {
        crate::sql::query("UPDATE documents SET owner_id = ? WHERE id = ?")
            .bind(owner)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    crate::sql::query("UPDATE documents SET modified = ? WHERE id = ?")
        .bind(crate::sql::now())
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if let Some(sp) = o.get("set_permissions") {
        share(&mut tx, "document", &[id], sp, false).await?;
    }
    crate::search::reindex_tx(&mut tx, &[id]).await?;
    tx.commit().await?;
    crate::files::refresh_filename(&st, id).await.ok();
    let r = load_row(&st, &u, id, false).await?;
    Ok(Json(
        docs_to_json(&st, &u, &[r], ver.0, true, &HashMap::new(), true)
            .await?
            .remove(0),
    ))
}

pub fn validate_cf(data_type: &str, v: &Value) -> ApiResult<()> {
    cf_error(data_type, v)
        .map_err(|msg| ApiError::Fields(json!({"custom_fields": [{"non_field_errors": [msg]}]})))
}

/// Why `v` is not a valid value for a custom field of `data_type`, if it is not.
pub fn cf_error(data_type: &str, v: &Value) -> Result<(), String> {
    if v.is_null() {
        return Ok(());
    }
    let ok = match data_type {
        "string" | "longtext" => {
            v.is_string()
                && v.as_str().unwrap().chars().count()
                    <= if data_type == "string" {
                        128
                    } else {
                        1_000_000
                    }
        }
        "url" => v
            .as_str()
            .is_some_and(|s| s.starts_with("http://") || s.starts_with("https://") || s.is_empty()),
        "date" => v
            .as_str()
            .is_some_and(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()),
        "boolean" => v.is_boolean(),
        "integer" => v.is_i64() || v.is_u64(),
        "float" => v.is_number(),
        "monetary" => v.as_str().is_some_and(|s| !s.is_empty()) || v.is_number(),
        "documentlink" => v.as_array().is_some_and(|a| a.iter().all(|x| x.is_i64())),
        "select" => v.is_string() || v.is_i64(),
        _ => true,
    };
    if ok {
        Ok(())
    } else {
        Err(format!("Value is not valid for a {data_type} field."))
    }
}

pub async fn delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    u.require("delete_document")?;
    require_change(&st, &u, id).await?;
    soft_delete(&st, &[id]).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn soft_delete(st: &AppState, ids: &[i64]) -> ApiResult<()> {
    let mut tx = st.pool.begin().await?;
    crate::sql::query(format!(
        "UPDATE documents SET deleted_at = ? WHERE id {IN_IDS}"
    ))
    .bind(crate::sql::now())
    .bind(id_list(ids))
    .execute(&mut *tx)
    .await?;
    crate::sql::query(format!("DELETE FROM documents_fts WHERE rowid {IN_IDS}"))
        .bind(id_list(ids))
        .execute(&mut *tx)
        .await?;
    tx.commit().await.map_err(Into::into)
}

// ---- files ----------------------------------------------------------------------------

pub async fn serve_file(
    path: std::path::PathBuf,
    req: Request,
    content_type: Option<&str>,
    disposition: String,
    etag: Option<String>,
) -> ApiResult<Response> {
    // our web page puts the time of the document's last change there, which comes with its new files
    let keep = req
        .uri()
        .query()
        .is_some_and(|q| url_pairs(q).iter().any(|(k, v)| k == "v" && !v.is_empty()));
    let r = crate::serve::file(
        req.method(),
        req.headers(),
        &path,
        content_type.unwrap_or("application/octet-stream"),
        &disposition,
        etag.as_deref(),
        keep,
    )
    .await;
    match r {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(ApiError::not_found()),
        other => Ok(other?),
    }
}

pub fn disposition(kind: &str, name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii() && c != '"' && c != '\\' && !c.is_control() {
                c
            } else {
                '_'
            }
        })
        .collect();
    let utf8: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("{kind}; filename=\"{ascii}\"; filename*=UTF-8''{utf8}")
}

pub struct FileSel {
    pub path: std::path::PathBuf,
    pub mime: String,
    pub name: String,
    pub etag: String,
}

/// The name the file of this row is given away under.
pub async fn public_name(st: &AppState, r: &Row, ending: &str) -> ApiResult<String> {
    let who: Option<String> = crate::sql::scalar("SELECT name FROM correspondents WHERE id = ?")
        .bind(r.get::<Option<i64>, _>("correspondent_id"))
        .fetch_optional(&st.pool)
        .await?;
    let (created, title): (String, String) = (r.get("created"), r.get("title"));
    Ok(crate::files::public_name(
        &created,
        who.as_deref(),
        &title,
        ending,
    ))
}

pub async fn select_file(
    st: &AppState,
    u: &AuthUser,
    id: i64,
    original: bool,
    include_deleted: bool,
) -> ApiResult<FileSel> {
    u.require("view_document")?;
    let r = load_row(st, u, id, include_deleted).await?;
    let archive: Option<String> = r.get("archive_filename");
    let stored: String = r.get("filename");
    let ending = match (original, &archive) {
        (false, Some(_)) => ".pdf".to_string(),
        _ => crate::files::ending(&stored),
    };
    let name = public_name(st, &r, &ending).await?;
    match (original, archive) {
        (false, Some(a)) => Ok(FileSel {
            path: st.cfg.archive_dir().join(a),
            mime: "application/pdf".into(),
            name,
            etag: r
                .get::<Option<String>, _>("archive_checksum")
                .unwrap_or_default(),
        }),
        _ => Ok(FileSel {
            path: st.cfg.originals_dir().join(stored),
            mime: r.get("mime_type"),
            name,
            etag: r.get("checksum"),
        }),
    }
}

pub async fn download(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Query(p): Query<Params>,
    req: Request,
) -> ApiResult<Response> {
    let f = select_file(
        &st,
        &u,
        id,
        p.get1("original").is_some_and(|v| v == "true"),
        false,
    )
    .await?;
    serve_file(
        f.path,
        req,
        Some(&f.mime),
        disposition("attachment", &f.name),
        Some(f.etag),
    )
    .await
}
/// The content type to show a file with. Imported documents can be of any type, and HTML or SVG opened from here
/// would run its scripts as the signed-in user: what can hold scripts is shown as text or only offered to save.
fn inline_type(mime: &str) -> &'static str {
    const SAFE: &[&str] = &[
        "application/pdf",
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/tiff",
        "image/webp",
        "image/bmp",
        "text/plain",
        "text/csv",
    ];
    match SAFE.iter().find(|s| **s == mime) {
        // without it browsers guess, and wrongly for umlauts
        Some(s) if s.starts_with("text/") => "text/plain; charset=utf-8",
        Some(s) => s,
        None if mime.starts_with("text/") || mime == "message/rfc822" => {
            "text/plain; charset=utf-8"
        }
        None => "application/octet-stream",
    }
}

/// About 150 dpi for a page of A4: enough to read, and to enlarge a little.
const PAGE_WIDTH: u32 = 1240;

/// One page as a picture, for browsers that cannot show a PDF inside a page, as on most phones.
pub async fn page(
    State(st): State<AppState>,
    u: AuthUser,
    Path((id, n)): Path<(i64, i32)>,
    req: Request,
) -> ApiResult<Response> {
    let f = select_file(&st, &u, id, false, false).await?;
    if f.mime != "application/pdf" || n < 1 {
        return Err(ApiError::not_found());
    }
    let tag = format!("\"{}-{n}\"", f.etag);
    let versioned = req.uri().query().is_some_and(|q| q.starts_with("v="));
    let headers = [
        (header::ETAG, tag.clone()),
        (header::CONTENT_TYPE, "image/webp".into()),
        (
            header::CACHE_CONTROL,
            crate::serve::keep_for(versioned).into(),
        ),
    ];
    let known = req.headers().get(header::IF_NONE_MATCH);
    if known.is_some_and(|k| k.as_bytes() == tag.as_bytes()) {
        return Ok((StatusCode::NOT_MODIFIED, headers).into_response());
    }
    let picture = tokio::task::spawn_blocking(move || {
        let pdf = std::fs::read(&f.path)?;
        crate::thumbs::file(&crate::render::render_page(&pdf, n - 1, PAGE_WIDTH)?)
    })
    .await
    .map_err(anyhow::Error::from)?;
    match picture {
        Ok(p) => Ok((headers, p).into_response()),
        Err(e) => {
            tracing::debug!("page {n} of document {id}: {e:#}");
            Err(ApiError::not_found())
        }
    }
}

pub async fn preview(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Query(p): Query<Params>,
    req: Request,
) -> ApiResult<Response> {
    let f = select_file(
        &st,
        &u,
        id,
        p.get1("original").is_some_and(|v| v == "true"),
        false,
    )
    .await?;
    serve_file(
        f.path,
        req,
        Some(inline_type(&f.mime)),
        disposition("inline", &f.name),
        Some(f.etag),
    )
    .await
}
pub async fn thumb(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    req: Request,
) -> ApiResult<Response> {
    u.require("view_document")?;
    let r = load_row(&st, &u, id, false).await?;
    let path = st.cfg.thumbs_dir().join(format!("{id:07}.webp"));
    let etag: String = r
        .get::<Option<String>, _>("archive_checksum")
        .unwrap_or_else(|| r.get("checksum"));
    serve_file(path, req, Some("image/webp"), "inline".into(), Some(etag)).await
}

pub async fn metadata(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    u.require("view_document")?;
    let r = load_row(&st, &u, id, false).await?;
    let orig = st.cfg.originals_dir().join(r.get::<String, _>("filename"));
    let arch: Option<String> = r.get("archive_filename");
    let size = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.len()).ok();
    Ok(Json(json!({
        "original_checksum": r.get::<String,_>("checksum"),
        "original_size": size(&orig),
        "original_mime_type": r.get::<String,_>("mime_type"),
        "media_filename": r.get::<String,_>("filename"),
        "has_archive_version": arch.is_some(),
        "original_metadata": [],
        "archive_checksum": r.get::<Option<String>,_>("archive_checksum"),
        "archive_media_filename": arch,
        "original_filename": r.get::<Option<String>,_>("original_filename"),
        "lang": st.cfg.ocr_language(),
        "archive_size": arch.as_ref().and_then(|a| size(&st.cfg.archive_dir().join(a))),
        "archive_metadata": [],
        "barcodes": [],
    })))
}

pub async fn suggestions(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    u.require("view_document")?;
    let r = load_row(&st, &u, id, false).await?;
    let text: String = r.get("content");
    let has = crate::filing::Assigned {
        correspondent: r.get("correspondent_id"),
        document_type: r.get("document_type_id"),
        ..Default::default()
    };
    let s = crate::filing::suggest(&st, &u, &text, &has).await?;
    Ok(Json(s))
}

pub async fn history(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    u.require("view_document")?;
    load_row(&st, &u, id, false).await?;
    Ok(Json(json!([])))
}

pub async fn notes_list(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    u.require("view_document")?;
    let r = load_row(&st, &u, id, false).await?;
    let v = docs_to_json(&st, &u, &[r], 10, false, &HashMap::new(), false).await?;
    Ok(Json(v[0]["notes"].clone()))
}
pub async fn notes_add(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("change_document")?;
    require_change(&st, &u, id).await?;
    let note = b
        .get("note")
        .and_then(|n| n.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ApiError::field("note", "This field may not be blank."))?;
    crate::sql::query("INSERT INTO notes (document_id, note, created, user_id) VALUES (?,?,?,?)")
        .bind(id)
        .bind(note)
        .bind(crate::sql::now())
        .bind(u.id)
        .execute(&st.pool)
        .await?;
    crate::search::reindex_document(&st.pool, id).await?;
    notes_list(State(st), u, Path(id)).await
}
pub async fn notes_delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("change_document")?;
    require_change(&st, &u, id).await?;
    let nid: i64 = p
        .get1("id")
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| ApiError::bad("id required"))?;
    crate::sql::query("DELETE FROM notes WHERE id = ? AND document_id = ?")
        .bind(nid)
        .bind(id)
        .execute(&st.pool)
        .await?;
    crate::search::reindex_document(&st.pool, id).await?;
    notes_list(State(st), u, Path(id)).await
}

pub async fn next_asn(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    u.require("view_document")?;
    let n: Option<i64> = crate::sql::scalar("SELECT max(archive_serial_number) FROM documents")
        .fetch_one(&st.pool)
        .await?;
    Ok(Json(json!(n.unwrap_or(0) + 1)))
}

pub async fn selection_data(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("view_document")?;
    let ids = super::bulk::resolve_selection(&st, &u, &b).await?;
    Ok(Json(selection_json(&st, &ids).await?))
}

pub async fn selection_json(st: &AppState, ids: &[i64]) -> ApiResult<Value> {
    let list = id_list(ids);
    // the + keeps SQLite from going through all ids again for every label
    let mut out = json!({});
    for (key, sql) in [
        (
            "selected_correspondents",
            format!(
                "SELECT c.id AS id, count(d.id) AS n FROM correspondents c LEFT JOIN documents d ON d.correspondent_id = c.id AND +d.id {IN_IDS} GROUP BY c.id"
            ),
        ),
        (
            "selected_tags",
            format!(
                "SELECT t.id AS id, count(dt.document_id) AS n FROM tags t LEFT JOIN document_tags dt ON dt.tag_id = t.id AND +dt.document_id {IN_IDS} GROUP BY t.id"
            ),
        ),
        (
            "selected_document_types",
            format!(
                "SELECT c.id AS id, count(d.id) AS n FROM document_types c LEFT JOIN documents d ON d.document_type_id = c.id AND +d.id {IN_IDS} GROUP BY c.id"
            ),
        ),
        (
            "selected_storage_paths",
            format!(
                "SELECT c.id AS id, count(d.id) AS n FROM storage_paths c LEFT JOIN documents d ON d.storage_path_id = c.id AND +d.id {IN_IDS} GROUP BY c.id"
            ),
        ),
        (
            "selected_custom_fields",
            format!(
                "SELECT c.id AS id, count(i.document_id) AS n FROM custom_fields c LEFT JOIN custom_field_instances i ON i.field_id = c.id AND +i.document_id {IN_IDS} GROUP BY c.id"
            ),
        ),
    ] {
        let rows = crate::sql::query(sql)
            .bind(&list)
            .fetch_all(&st.pool)
            .await?;
        out[key] = rows
            .iter()
            .map(|r| json!({"id": r.get::<i64,_>("id"), "document_count": r.get::<i64,_>("n")}))
            .collect::<Vec<_>>()
            .into();
    }
    Ok(out)
}
