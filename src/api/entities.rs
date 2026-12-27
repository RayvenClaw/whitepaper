//! Tags, correspondents, document types, storage paths: one generic CRUD implementation.
use super::util::*;
use crate::api::extract::{Json, Path};
use crate::{
    auth::AuthUser,
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode, Uri},
};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy)]
pub enum Ty {
    Text,
    Int,
    Bool,
}

pub struct Entity {
    pub table: &'static str,
    pub kind: &'static str, // permission/object type, e.g. "tag"
    pub extra: &'static [(&'static str, Ty)],
    pub doc_count_sql: &'static str, // expression over the `count_join` alias `c`
    /// `{seen}` stands for the documents that count.
    pub count_join: &'static str,
    /// The documents that have it.
    documents: &'static str,
}

pub const TAGS: Entity = Entity {
    table: "tags",
    kind: "tag",
    extra: &[("color", Ty::Text), ("is_inbox_tag", Ty::Bool)],
    doc_count_sql: "coalesce(c.n, 0)",
    count_join: "LEFT JOIN (SELECT tag_id AS k, count(*) AS n FROM document_tags WHERE document_id {seen} GROUP BY tag_id) c ON c.k = t.id",
    documents: "SELECT document_id FROM document_tags WHERE tag_id = ?",
};
pub const CORRESPONDENTS: Entity = Entity {
    table: "correspondents",
    kind: "correspondent",
    extra: &[],
    doc_count_sql: "coalesce(c.n, 0)",
    count_join: "LEFT JOIN (SELECT correspondent_id AS k, count(*) AS n, max(created) AS last FROM documents d INDEXED BY documents_corr_created WHERE deleted_at IS NULL AND {seen} GROUP BY correspondent_id) c ON c.k = t.id",
    documents: "SELECT id FROM documents WHERE correspondent_id = ?",
};
pub const DOCUMENT_TYPES: Entity = Entity {
    table: "document_types",
    kind: "documenttype",
    extra: &[],
    doc_count_sql: "coalesce(c.n, 0)",
    count_join: "LEFT JOIN (SELECT document_type_id AS k, count(*) AS n FROM documents d INDEXED BY documents_type_live WHERE deleted_at IS NULL AND {seen} GROUP BY document_type_id) c ON c.k = t.id",
    documents: "SELECT id FROM documents WHERE document_type_id = ?",
};
pub const STORAGE_PATHS: Entity = Entity {
    table: "storage_paths",
    kind: "storagepath",
    extra: &[("path", Ty::Text)],
    doc_count_sql: "coalesce(c.n, 0)",
    count_join: "LEFT JOIN (SELECT storage_path_id AS k, count(*) AS n FROM documents d INDEXED BY documents_path_live WHERE deleted_at IS NULL AND {seen} GROUP BY storage_path_id) c ON c.k = t.id",
    documents: "SELECT id FROM documents WHERE storage_path_id = ?",
};

const MATCH: &[(&str, Ty)] = &[
    ("match", Ty::Text),
    ("matching_algorithm", Ty::Int),
    ("is_insensitive", Ty::Bool),
];

/// Whether files can be named by this template.
fn check_path(path: &Value) -> ApiResult<()> {
    let wrong = |why: &str| ApiError::field("path", why);
    let path = match path {
        Value::Null => return Err(wrong("This field is required.")),
        p => text_in("path", p)?,
    };
    if path.trim().is_empty() {
        return Err(wrong("This field may not be blank."));
    }
    crate::files::check_template(&path).map_err(|e| wrong(&e))
}

impl Entity {
    fn columns(&self) -> impl Iterator<Item = &(&'static str, Ty)> {
        self.extra.iter().chain(MATCH.iter())
    }
    fn perm(&self, action: &str) -> String {
        format!("{action}_{}", self.kind)
    }

    async fn to_json(
        &self,
        st: &AppState,
        r: &crate::sql::Row,
        full_perms: bool,
    ) -> ApiResult<Value> {
        let id: i64 = r.get("id");
        let name: String = r.get("name");
        let owner: Option<i64> = r.get("owner_id");
        let mut m = Map::new();
        m.insert("id".into(), id.into());
        m.insert("slug".into(), slugify(&name).into());
        m.insert("name".into(), name.into());
        for (c, ty) in self.columns() {
            m.insert(
                c.to_string(),
                match ty {
                    Ty::Text => row_str(r, c),
                    Ty::Int => row_i(r, c),
                    Ty::Bool => row_b(r, c),
                },
            );
        }
        if self.kind == "tag" {
            let color = r.get::<String, _>("color");
            m.insert("text_color".into(), tag_text_color(&color).into());
            m.insert("parent".into(), Value::Null);
            m.insert("children".into(), json!([]));
        }
        m.insert("document_count".into(), row_i(r, "document_count"));
        if self.kind == "correspondent" {
            m.insert(
                "last_correspondence".into(),
                row_str(r, "last_correspondence"),
            );
        }
        m.insert("owner".into(), owner.into());
        m.insert("user_can_change".into(), row_b(r, "can_change"));
        if full_perms {
            m.insert(
                "permissions".into(),
                perms_json(&st.pool, self.kind, id).await?,
            );
        }
        Ok(Value::Object(m))
    }

    fn select(&self, u: &AuthUser) -> String {
        let extra = if self.kind == "correspondent" {
            ", c.last AS last_correspondence"
        } else {
            ""
        };
        format!(
            "SELECT t.*, {} AS can_change, {} AS document_count{extra} FROM {} t {}",
            u.changeable(self.kind, "t"),
            self.doc_count_sql,
            self.table,
            self.counted(u)
        )
    }

    fn filters(&self, u: &AuthUser, p: &Params) -> Qb {
        let mut qb = Qb::default();
        qb.push(u.visible(self.kind, "t"), vec![]);
        for (k, v) in p {
            if text_lookup(&mut qb, "t.name", "name", k, v) {
                continue;
            }
            match k.as_str() {
                "id" | "id__in" => {
                    let ids: Vec<i64> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                    qb.in_list("t.id", &ids, false)
                }
                "id__none" => {
                    let ids: Vec<i64> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                    qb.in_list("t.id", &ids, true)
                }
                "is_inbox_tag" if self.kind == "tag" => qb.push(
                    "t.is_inbox_tag = ?",
                    vec![Bind::Int(matches!(v.as_str(), "true" | "1" | "True") as i64)],
                ),
                "owner__id" | "owner__id__in" => {
                    let ids: Vec<i64> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                    qb.in_list("t.owner_id", &ids, false)
                }
                "owner__id__none" => {
                    let ids: Vec<i64> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                    qb.in_list("t.owner_id", &ids, true)
                }
                "owner__isnull" => qb.push(
                    format!(
                        "t.owner_id IS {}NULL",
                        if v == "true" { "" } else { "NOT " }
                    ),
                    vec![],
                ),
                "matching_algorithm" => qb.push(
                    "t.matching_algorithm = ?",
                    vec![Bind::Int(v.parse().unwrap_or(-1))],
                ),
                "document_count__gt" => qb.push(
                    format!("{} > ?", self.doc_count_sql),
                    vec![Bind::Int(v.parse().unwrap_or(0))],
                ),
                "document_count__lt" => qb.push(
                    format!("{} < ?", self.doc_count_sql),
                    vec![Bind::Int(v.parse().unwrap_or(0))],
                ),
                _ => {}
            }
        }
        qb
    }

    fn order(&self, p: &Params) -> String {
        let spec = p.get1("ordering").unwrap_or("name");
        let mut parts = vec![];
        for f in spec.split(',').filter(|s| !s.is_empty()) {
            let (desc, f) = f.strip_prefix('-').map(|x| (true, x)).unwrap_or((false, f));
            let col = match f {
                "name" => "t.name COLLATE names".to_string(),
                "id" | "match" | "matching_algorithm" | "is_insensitive" | "color" | "path"
                | "is_inbox_tag" => format!("t.{f}"),
                "document_count" => "document_count".to_string(),
                "owner" => "t.owner_id".to_string(),
                "last_correspondence" if self.kind == "correspondent" => {
                    "last_correspondence".to_string()
                }
                _ => continue,
            };
            parts.push(format!("{col} {}", if desc { "DESC" } else { "ASC" }));
        }
        if parts.is_empty() {
            "t.name COLLATE names ASC".into()
        } else {
            parts.join(", ")
        }
    }

    pub async fn list(
        &self,
        st: &AppState,
        u: &AuthUser,
        headers: &HeaderMap,
        uri: &Uri,
        p: &Params,
    ) -> ApiResult<Value> {
        u.require(&self.perm("view"))?;
        let qb = self.filters(u, p);
        let pg = page_params(p);
        let w = qb.where_sql();
        let all: Vec<i64> = bind_scalar(
            crate::sql::scalar(format!(
                "SELECT t.id FROM {} t {}{w} ORDER BY {}",
                self.table,
                self.counted(u),
                self.order(p)
            )),
            &qb.binds,
        )
        .fetch_all(&st.pool)
        .await?;
        let count = all.len() as i64;
        let page = all.iter().skip(pg.skip() as usize).take(pg.size as usize);
        let page: Vec<i64> = page.copied().collect();
        let rows = crate::sql::query(format!(
            "{} WHERE t.id {IN_IDS} ORDER BY {}",
            self.select(u),
            self.order(p)
        ))
        .bind(id_list(&page))
        .fetch_all(&st.pool)
        .await?;
        let full = p.flag("full_perms");
        let mut out = vec![];
        for r in &rows {
            out.push(self.to_json(st, r, full).await?);
        }
        let mut env = envelope(headers, uri, &pg, count, all, out)?;
        if self.kind == "tag" {
            env["display_count"] = count.into();
        }
        Ok(env)
    }

    pub async fn get(&self, st: &AppState, u: &AuthUser, id: i64, full: bool) -> ApiResult<Value> {
        u.require(&self.perm("view"))?;
        let sql = format!(
            "{} WHERE t.id = ? AND {}",
            self.select(u),
            u.visible(self.kind, "t")
        );
        let r = crate::sql::query(&sql)
            .bind(id)
            .fetch_optional(&st.pool)
            .await?
            .ok_or_else(ApiError::not_found)?;
        self.to_json(st, &r, full).await
    }

    /// All field errors at once, keyed by field, like DRF serializers report them.
    fn field_errors(&self, o: &Map<String, Value>, partial: bool) -> Map<String, Value> {
        let mut e = Map::new();
        let mut add = |f: &str, m: String| {
            e.entry(f.to_string())
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .unwrap()
                .push(Value::String(m));
        };
        match o.get("name") {
            Some(n) if n.as_str().is_none_or(|s| s.trim().is_empty()) => add(
                "name",
                if n.is_null() {
                    "This field may not be null.".into()
                } else {
                    "This field may not be blank.".into()
                },
            ),
            None if !partial => add("name", "This field is required.".into()),
            _ => {}
        }
        if self.kind == "tag" {
            if let Some(c) = o.get("color") {
                let ok = c.as_str().is_some_and(|c| {
                    c.len() == 7
                        && c.starts_with('#')
                        && c[1..].chars().all(|x| x.is_ascii_hexdigit())
                });
                if !ok {
                    add("color", "Invalid color.".into());
                }
            } else if !partial {
                // paperless-ngx requires a colour on create only when it cannot default one; the model defaults it
            }
        }
        if let Some(a) = o.get("matching_algorithm") {
            match a.as_i64() {
                Some(i) if (0..=6).contains(&i) => {}
                Some(i) => add(
                    "matching_algorithm",
                    format!("\"{i}\" is not a valid choice."),
                ),
                None => add("matching_algorithm", "A valid integer is required.".into()),
            }
        }
        // every new document is compared with it; the same limit as upstream
        if o.get("match")
            .and_then(|m| m.as_str())
            .is_some_and(|m| m.chars().count() > crate::matching::MAX_PATTERN)
        {
            add(
                "match",
                format!(
                    "Ensure this field has no more than {} characters.",
                    crate::matching::MAX_PATTERN
                ),
            );
        }
        if o.get("matching_algorithm").and_then(|x| x.as_i64()) == Some(4)
            && let Some(re) = o.get("match").and_then(|m| m.as_str())
            && regex_lite_invalid(re)
        {
            add("match", "Invalid regular expression.".into());
        }
        e
    }

    fn parse_body(&self, body: &Value, partial: bool) -> ApiResult<Vec<(&'static str, Bind)>> {
        let o = obj(body)?;
        let errs = self.field_errors(o, partial);
        if !errs.is_empty() {
            return Err(ApiError::Fields(Value::Object(errs)));
        }
        let mut out = vec![];
        if let Some(n) = o.get("name") {
            let n = n
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ApiError::field("name", "This field may not be blank."))?;
            out.push(("name", Bind::Text(n.to_string())));
        } else if !partial {
            return Err(ApiError::field("name", "This field is required."));
        }
        if self.kind == "tag" && o.get("parent").is_some_and(|p| !p.is_null()) {
            return Err(ApiError::field(
                "parent",
                "This server has no tags inside other tags.",
            ));
        }
        for (c, ty) in self.columns() {
            let Some(v) = o.get(*c) else { continue };
            let b = match ty {
                Ty::Text => Bind::Text(if v.is_null() {
                    String::new()
                } else {
                    v.as_str()
                        .ok_or_else(|| ApiError::field(c, "Not a valid string."))?
                        .to_string()
                }),
                Ty::Int => Bind::Int(
                    v.as_i64()
                        .ok_or_else(|| ApiError::field(c, "A valid integer is required."))?,
                ),
                Ty::Bool => Bind::Int(
                    v.as_bool()
                        .ok_or_else(|| ApiError::field(c, "Must be a valid boolean."))?
                        as i64,
                ),
            };
            if *c == "matching_algorithm"
                && let Bind::Int(i) = b
                && !(0..=6).contains(&i)
            {
                return Err(ApiError::field(
                    c,
                    &format!("\"{i}\" is not a valid choice."),
                ));
            }
            if *c == "match"
                && o.get("matching_algorithm").and_then(|x| x.as_i64()) == Some(4)
                && let Bind::Text(re) = &b
                && regex_lite_invalid(re)
            {
                return Err(ApiError::field("match", "Invalid regular expression."));
            }
            out.push((c, b));
        }
        Ok(out)
    }

    async fn check_unique(
        &self,
        st: &AppState,
        name: &str,
        owner: Option<i64>,
        except: Option<i64>,
    ) -> ApiResult<()> {
        let n: i64 = crate::sql::scalar(format!("SELECT count(*) FROM {} WHERE name = ? COLLATE BINARY AND owner_id IS ? AND id IS NOT ?", self.table))
            .bind(name).bind(owner).bind(except).fetch_one(&st.pool).await?;
        if n > 0 {
            return Err(ApiError::Fields(
                json!({"non_field_errors": ["Object violates owner / name unique constraint"]}),
            ));
        }
        Ok(())
    }

    pub async fn create(
        &self,
        st: &AppState,
        u: &AuthUser,
        body: Value,
    ) -> ApiResult<(StatusCode, Value)> {
        u.require(&self.perm("add"))?;
        let cols = self.parse_body(&body, false)?;
        let owner = match body.get("owner") {
            Some(v) => owner_in(&st.pool, v).await?,
            None => Some(u.id),
        };
        check_perms(&st.pool, body.get("set_permissions")).await?;
        if self.kind == "storagepath" {
            check_path(body.get("path").unwrap_or(&Value::Null))?;
        }
        let name = body["name"].as_str().unwrap_or("").trim().to_string();
        self.check_unique(st, &name, owner, None).await?;
        let mut names: Vec<&str> = cols.iter().map(|(c, _)| *c).collect();
        names.push("owner_id");
        let mut binds: Vec<Bind> = cols.into_iter().map(|(_, b)| b).collect();
        binds.push(owner.map(Bind::Int).unwrap_or(Bind::Text(String::new())));
        // NULL owner requires a real NULL bind
        let sql = format!(
            "INSERT INTO {} ({}) VALUES ({})",
            self.table,
            names
                .iter()
                .map(|n| if *n == "match" {
                    "\"match\"".to_string()
                } else {
                    n.to_string()
                })
                .collect::<Vec<_>>()
                .join(","),
            vec!["?"; names.len()].join(",")
        );
        let mut q = crate::sql::query(&sql);
        let last = binds.len() - 1;
        for (i, b) in binds.iter().enumerate() {
            q = if i == last && owner.is_none() {
                q.bind(None::<i64>)
            } else {
                match b {
                    Bind::Text(s) => q.bind(s.as_str()),
                    Bind::Int(n) => q.bind(*n),
                    Bind::Real(f) => q.bind(*f),
                }
            };
        }
        let id = q.execute(&st.pool).await?.last_insert_rowid();
        if let Some(sp) = body.get("set_permissions") {
            set_perms(&st.pool, self.kind, id, sp).await?;
        }
        Ok((StatusCode::CREATED, self.get(st, u, id, false).await?))
    }

    pub async fn update(
        &self,
        st: &AppState,
        u: &AuthUser,
        id: i64,
        body: Value,
        partial: bool,
    ) -> ApiResult<Value> {
        u.require(&self.perm("change"))?;
        let can: i64 = crate::sql::scalar(format!(
            "SELECT count(*) FROM {} t WHERE t.id = ? AND {}",
            self.table,
            u.changeable(self.kind, "t")
        ))
        .bind(id)
        .fetch_one(&st.pool)
        .await?;
        let exists: i64 = crate::sql::scalar(format!(
            "SELECT count(*) FROM {} t WHERE t.id = ? AND {}",
            self.table,
            u.visible(self.kind, "t")
        ))
        .bind(id)
        .fetch_one(&st.pool)
        .await?;
        if exists == 0 {
            return Err(ApiError::not_found());
        }
        if can == 0 {
            return Err(ApiError::forbidden());
        }
        guard_sharing(&st.pool, u, self.kind, self.table, id, &body).await?;
        if self.kind == "storagepath"
            && let Some(path) = body.get("path")
        {
            // one that is there already may come from paperless-ngx; other things about it can still be changed
            let now: String = crate::sql::scalar("SELECT path FROM storage_paths WHERE id = ?")
                .bind(id)
                .fetch_one(&st.pool)
                .await?;
            if path.as_str() != Some(&now) {
                check_path(path)?;
            }
        }
        let cols = self.parse_body(&body, partial)?;
        let cur_owner: Option<i64> =
            crate::sql::scalar(format!("SELECT owner_id FROM {} WHERE id = ?", self.table))
                .bind(id)
                .fetch_one(&st.pool)
                .await?;
        let owner = match body.get("owner") {
            Some(v) => owner_in(&st.pool, v).await?,
            None => cur_owner,
        };
        check_perms(&st.pool, body.get("set_permissions")).await?;
        if let Some(n) = body.get("name").and_then(|n| n.as_str()) {
            self.check_unique(st, n.trim(), owner, Some(id)).await?;
        }
        let before = self.shows(st, id).await?;
        if !cols.is_empty() {
            let sets = cols
                .iter()
                .map(|(c, _)| {
                    if *c == "match" {
                        "\"match\" = ?".to_string()
                    } else {
                        format!("{c} = ?")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let binds: Vec<Bind> = cols.into_iter().map(|(_, b)| b).collect();
            let sql = format!("UPDATE {} SET {sets} WHERE id = ?", self.table);
            bind_all(crate::sql::query(&sql), &binds)
                .bind(id)
                .execute(&st.pool)
                .await?;
        }
        if body.get("owner").is_some() {
            crate::sql::query(format!(
                "UPDATE {} SET owner_id = ? WHERE id = ?",
                self.table
            ))
            .bind(owner)
            .bind(id)
            .execute(&st.pool)
            .await?;
        }
        if let Some(sp) = body.get("set_permissions") {
            set_perms(&st.pool, self.kind, id, sp).await?;
        }
        // a colour or a rule changes nothing about the documents
        let after = self.shows(st, id).await?;
        if after != before {
            self.follow(st, self.documents(st, id).await?).await?;
        }
        self.get(st, u, id, false).await
    }

    /// Joins the number of documents with each label, of those `u` may see.
    fn counted(&self, u: &AuthUser) -> String {
        let seen = u.visible("document", "d");
        let seen = match (self.kind, u.is_superuser) {
            // most documents are not in the trash, so it is faster to leave those out that are
            ("tag", true) => {
                "NOT IN (SELECT id FROM documents WHERE deleted_at IS NOT NULL)".to_string()
            }
            ("tag", false) => {
                format!("IN (SELECT d.id FROM documents d WHERE d.deleted_at IS NULL AND {seen})")
            }
            _ => seen,
        };
        self.count_join.replace("{seen}", &seen)
    }

    async fn documents(&self, st: &AppState, id: i64) -> ApiResult<Vec<i64>> {
        Ok(crate::sql::scalar(self.documents)
            .bind(id)
            .fetch_all(&st.pool)
            .await?)
    }

    /// What of it can be found in its documents: its name, or how their files are named.
    async fn shows(&self, st: &AppState, id: i64) -> ApiResult<String> {
        let col = match self.kind {
            "storagepath" => "path",
            _ => "name",
        };
        Ok(
            crate::sql::scalar(format!("SELECT {col} FROM {} WHERE id = ?", self.table))
                .bind(id)
                .fetch_one(&st.pool)
                .await?,
        )
    }

    /// Its documents are found by its new name, and their files get theirs.
    async fn follow(&self, st: &AppState, documents: Vec<i64>) -> ApiResult<()> {
        if self.kind != "storagepath" {
            crate::search::reindex(&st.pool, &documents).await?;
        }
        crate::files::refresh_filenames(st, documents).await?;
        Ok(())
    }

    pub async fn delete(&self, st: &AppState, u: &AuthUser, id: i64) -> ApiResult<StatusCode> {
        u.require(&self.perm("delete"))?;
        let exists: i64 = crate::sql::scalar(format!(
            "SELECT count(*) FROM {} t WHERE t.id = ? AND {}",
            self.table,
            u.visible(self.kind, "t")
        ))
        .bind(id)
        .fetch_one(&st.pool)
        .await?;
        if exists == 0 {
            return Err(ApiError::not_found());
        }
        let can: i64 = crate::sql::scalar(format!(
            "SELECT count(*) FROM {} t WHERE t.id = ? AND {}",
            self.table,
            u.changeable(self.kind, "t")
        ))
        .bind(id)
        .fetch_one(&st.pool)
        .await?;
        if can == 0 {
            return Err(ApiError::forbidden());
        }
        let affected = self.documents(st, id).await?;
        crate::sql::query(format!("DELETE FROM {} WHERE id = ?", self.table))
            .bind(id)
            .execute(&st.pool)
            .await?;
        crate::sql::query("DELETE FROM object_perms WHERE object_type = ? AND object_id = ?")
            .bind(self.kind)
            .bind(id)
            .execute(&st.pool)
            .await?;
        self.follow(st, affected).await?;
        Ok(StatusCode::NO_CONTENT)
    }
}

/// Cheap sanity check for user-supplied regexes (full engine validation happens in the matcher).
fn regex_lite_invalid(re: &str) -> bool {
    crate::matching::compile_regex(re, true).is_err()
}

macro_rules! entity_routes {
    ($modname:ident, $ent:expr) => {
        pub mod $modname {
            use super::*;
            pub async fn list(
                State(st): State<AppState>,
                u: AuthUser,
                h: HeaderMap,
                uri: Uri,
                Query(p): Query<Params>,
            ) -> ApiResult<Json<Value>> {
                Ok(Json($ent.list(&st, &u, &h, &uri, &p).await?))
            }
            pub async fn get(
                State(st): State<AppState>,
                u: AuthUser,
                Path(id): Path<i64>,
                Query(p): Query<Params>,
            ) -> ApiResult<Json<Value>> {
                Ok(Json($ent.get(&st, &u, id, p.flag("full_perms")).await?))
            }
            pub async fn create(
                State(st): State<AppState>,
                u: AuthUser,
                Json(b): Json<Value>,
            ) -> ApiResult<(StatusCode, Json<Value>)> {
                let (s, v) = $ent.create(&st, &u, b).await?;
                Ok((s, Json(v)))
            }
            pub async fn put(
                State(st): State<AppState>,
                u: AuthUser,
                Path(id): Path<i64>,
                Json(b): Json<Value>,
            ) -> ApiResult<Json<Value>> {
                Ok(Json($ent.update(&st, &u, id, b, false).await?))
            }
            pub async fn patch(
                State(st): State<AppState>,
                u: AuthUser,
                Path(id): Path<i64>,
                Json(b): Json<Value>,
            ) -> ApiResult<Json<Value>> {
                Ok(Json($ent.update(&st, &u, id, b, true).await?))
            }
            pub async fn delete(
                State(st): State<AppState>,
                u: AuthUser,
                Path(id): Path<i64>,
            ) -> ApiResult<StatusCode> {
                $ent.delete(&st, &u, id).await
            }
        }
    };
}
entity_routes!(tags, TAGS);
entity_routes!(correspondents, CORRESPONDENTS);
entity_routes!(document_types, DOCUMENT_TYPES);
entity_routes!(storage_paths, STORAGE_PATHS);

/// Same luminance rule as paperless-ngx's `TagSerializer.get_text_color`.
pub fn tag_text_color(color: &str) -> &'static str {
    let h = color.trim_start_matches('#');
    let c = |i: usize| {
        h.get(i..i + 2)
            .and_then(|x| u8::from_str_radix(x, 16).ok())
            .map(|v| v as f64 / 256.0)
    };
    match (c(0), c(2), c(4)) {
        (Some(r), Some(g), Some(b)) => {
            let lum = (0.299 * r * r + 0.587 * g * g + 0.114 * b * b).sqrt();
            if lum < 0.53 { "#ffffff" } else { "#000000" }
        }
        _ => "#000000",
    }
}
