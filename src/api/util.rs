//! Shared helpers: query parsing, SQL builder, pagination envelope, JSON conversions.
use crate::error::{ApiError, ApiResult};
use axum::http::{HeaderMap, Uri};
use serde_json::{Map, Value, json};
use sqlx::{Row, SqlitePool, sqlite::SqliteRow};

pub type Params = Vec<(String, String)>;

pub trait ParamsExt {
    fn get1(&self, k: &str) -> Option<&str>;
    fn flag(&self, k: &str) -> bool;
}
impl ParamsExt for Params {
    fn get1(&self, k: &str) -> Option<&str> {
        self.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
    fn flag(&self, k: &str) -> bool {
        matches!(self.get1(k), Some("true" | "1" | "True"))
    }
}

#[derive(Clone, Debug)]
pub enum Bind {
    Text(String),
    Int(i64),
    Real(f64),
}

#[derive(Default)]
pub struct Qb {
    pub wheres: Vec<String>,
    pub binds: Vec<Bind>,
}

impl Qb {
    pub fn push(&mut self, sql: impl Into<String>, binds: Vec<Bind>) {
        self.wheres.push(sql.into());
        self.binds.extend(binds);
    }
    pub fn where_sql(&self) -> String {
        if self.wheres.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", self.wheres.join(" AND "))
        }
    }
    pub fn in_list(&mut self, col: &str, ids: &[i64], negate: bool) {
        if ids.is_empty() {
            self.push(if negate { "1=1" } else { "1=0" }, vec![]);
            return;
        }
        let ph = vec!["?"; ids.len()].join(",");
        self.push(
            format!("{col} {}IN ({ph})", if negate { "NOT " } else { "" }),
            ids.iter().map(|i| Bind::Int(*i)).collect(),
        );
    }
}

pub fn bind_all<'q>(
    mut q: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>,
    binds: &'q [Bind],
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
    for b in binds {
        q = match b {
            Bind::Text(s) => q.bind(s.as_str()),
            Bind::Int(i) => q.bind(*i),
            Bind::Real(f) => q.bind(*f),
        };
    }
    q
}

pub fn bind_scalar<'q, O>(
    mut q: sqlx::query::QueryScalar<'q, sqlx::Sqlite, O, sqlx::sqlite::SqliteArguments>,
    binds: &'q [Bind],
) -> sqlx::query::QueryScalar<'q, sqlx::Sqlite, O, sqlx::sqlite::SqliteArguments> {
    for b in binds {
        q = match b {
            Bind::Text(s) => q.bind(s.as_str()),
            Bind::Int(i) => q.bind(*i),
            Bind::Real(f) => q.bind(*f),
        };
    }
    q
}

pub fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Apply a text lookup (`field`, `field__iexact`, `__icontains`, ...) to a column; returns true if handled.
pub fn text_lookup(qb: &mut Qb, col: &str, field: &str, key: &str, val: &str) -> bool {
    let Some(rest) = key.strip_prefix(field) else {
        return false;
    };
    let (sql, bind) = match rest {
        "" | "__iexact" => (format!("{col} = ? COLLATE NOCASE"), val.to_string()),
        "__exact" => (format!("{col} = ?"), val.to_string()),
        "__icontains" | "__contains" => (
            format!("{col} LIKE ? ESCAPE '\\'"),
            format!("%{}%", like_escape(val)),
        ),
        "__istartswith" | "__startswith" => (
            format!("{col} LIKE ? ESCAPE '\\'"),
            format!("{}%", like_escape(val)),
        ),
        "__iendswith" | "__endswith" => (
            format!("{col} LIKE ? ESCAPE '\\'"),
            format!("%{}", like_escape(val)),
        ),
        "__isnull" => {
            let null = matches!(val, "true" | "1" | "True");
            qb.push(
                format!("{col} IS {}NULL", if null { "" } else { "NOT " }),
                vec![],
            );
            return true;
        }
        _ => return false,
    };
    qb.push(sql, vec![Bind::Text(bind)]);
    true
}

pub fn base_url(headers: &HeaderMap) -> String {
    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get("host"))
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost");
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("http");
    format!("{proto}://{host}")
}

fn page_link(headers: &HeaderMap, uri: &Uri, page: i64) -> String {
    let mut pairs: Vec<(String, String)> = uri.query().map(url_pairs).unwrap_or_default();
    pairs.retain(|(k, _)| k != "page");
    pairs.push(("page".into(), page.to_string()));
    let qs = pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{}{}?{}", base_url(headers), uri.path(), qs)
}

pub fn url_pairs(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|s| !s.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (dec(k), dec(v))
        })
        .collect()
}

fn dec(s: &str) -> String {
    let s = s.replace('+', " ");
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~,".contains(&b) {
            o.push(b as char)
        } else {
            o.push_str(&format!("%{b:02X}"))
        }
    }
    o
}

pub struct Page {
    pub page: i64,
    pub size: i64,
}

pub fn page_params(p: &Params) -> Page {
    let size = p
        .get1("page_size")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(25)
        .min(100_000);
    let page = p
        .get1("page")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(1);
    Page { page, size }
}

pub fn envelope(
    headers: &HeaderMap,
    uri: &Uri,
    pg: &Page,
    count: i64,
    all: Vec<i64>,
    results: Vec<Value>,
) -> ApiResult<Value> {
    let pages = ((count + pg.size - 1) / pg.size).max(1);
    if pg.page > pages {
        return Err(ApiError::Detail(
            axum::http::StatusCode::NOT_FOUND,
            "Invalid page.".into(),
        ));
    }
    Ok(json!({
        "count": count,
        "next": (pg.page < pages).then(|| page_link(headers, uri, pg.page + 1)),
        "previous": (pg.page > 1).then(|| page_link(headers, uri, pg.page - 1)),
        "all": all,
        "results": results,
    }))
}

pub fn simple_envelope(results: Vec<Value>) -> Value {
    let all: Vec<Value> = results
        .iter()
        .filter_map(|r| r.get("id").cloned())
        .collect();
    json!({"count": results.len(), "next": null, "previous": null, "all": all, "results": results})
}

pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
            dash = false
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true
        }
    }
    out.trim_matches('-').to_string()
}

pub fn row_str(r: &SqliteRow, c: &str) -> Value {
    r.try_get::<Option<String>, _>(c)
        .ok()
        .flatten()
        .map(Value::String)
        .unwrap_or(Value::Null)
}
pub fn row_i(r: &SqliteRow, c: &str) -> Value {
    r.try_get::<Option<i64>, _>(c)
        .ok()
        .flatten()
        .map(Value::from)
        .unwrap_or(Value::Null)
}
pub fn row_b(r: &SqliteRow, c: &str) -> Value {
    Value::Bool(r.try_get::<i64, _>(c).unwrap_or(0) != 0)
}

/// permissions object for an owned object: {view:{users,groups}, change:{users,groups}}
pub async fn perms_json(pool: &SqlitePool, kind: &str, id: i64) -> ApiResult<Value> {
    let mut v = json!({"view": {"users": [], "groups": []}, "change": {"users": [], "groups": []}});
    for r in crate::sql::query("SELECT subject_type, subject_id, perm FROM object_perms WHERE object_type = ? AND object_id = ?")
        .bind(kind).bind(id).fetch_all(pool).await? {
        let perm: String = r.get("perm");
        let st: String = r.get("subject_type");
        let list = v[&perm][if st == "user" { "users" } else { "groups" }].as_array_mut().unwrap();
        list.push(Value::from(r.get::<i64, _>("subject_id")));
    }
    Ok(v)
}

/// Replace object permissions from `set_permissions` body.
pub async fn set_perms(pool: &SqlitePool, kind: &str, id: i64, sp: &Value) -> ApiResult<()> {
    crate::sql::query("DELETE FROM object_perms WHERE object_type = ? AND object_id = ?")
        .bind(kind)
        .bind(id)
        .execute(pool)
        .await?;
    for perm in ["view", "change"] {
        for (sub, key) in [("user", "users"), ("group", "groups")] {
            if let Some(arr) = sp
                .get(perm)
                .and_then(|p| p.get(key))
                .and_then(|a| a.as_array())
            {
                for sid in arr.iter().filter_map(|x| x.as_i64()) {
                    crate::sql::query("INSERT OR IGNORE INTO object_perms (object_type, object_id, subject_type, subject_id, perm) VALUES (?,?,?,?,?)")
                        .bind(kind).bind(id).bind(sub).bind(sid).bind(perm).execute(pool).await?;
                }
            }
        }
    }
    Ok(())
}

pub fn obj(v: &Value) -> ApiResult<&Map<String, Value>> {
    v.as_object()
        .ok_or_else(|| ApiError::bad("Invalid data. Expected a dictionary."))
}
