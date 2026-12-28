//! Shared helpers: query parsing, SQL builder, pagination envelope, JSON conversions.
use crate::error::{ApiError, ApiResult};
use crate::sql::{FromValue, Query, Row, Scalar};
use axum::http::{HeaderMap, Uri};
use serde_json::{Map, Value, json};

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
        self.push(
            format!("{col} {}{IN_IDS}", if negate { "NOT " } else { "" }),
            vec![Bind::Text(id_list(ids))],
        );
    }
}

fn bind_values(mut q: Query, binds: &[Bind]) -> Query {
    for b in binds {
        q = match b {
            Bind::Text(s) => q.bind(s.as_str()),
            Bind::Int(i) => q.bind(*i),
            Bind::Real(f) => q.bind(*f),
        };
    }
    q
}

pub fn bind_all(q: Query, binds: &[Bind]) -> Query {
    bind_values(q, binds)
}

pub fn bind_scalar<O: FromValue>(mut q: Scalar<O>, binds: &[Bind]) -> Scalar<O> {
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
        // NOCASE knows only the letters from A to Z, but can use an index
        "" | "__iexact" if val.is_ascii() => (format!("{col} = ? COLLATE NOCASE"), val.to_string()),
        "" | "__iexact" => (format!("{col} LIKE ? ESCAPE '\\'"), like_escape(val)),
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

/// A condition for a list of ids of any length, which is bound as one text (`id_list`): SQLite takes no more
/// than 32 766 `?`, and an archive may have more documents.
pub const IN_IDS: &str = "IN (SELECT value FROM json_each(?))";
pub fn id_list(ids: &[i64]) -> String {
    json!(ids).to_string()
}

pub struct Page {
    pub page: i64,
    pub size: i64,
}
impl Page {
    /// How many there are on the pages before.
    pub fn skip(&self) -> i64 {
        (self.page - 1).saturating_mul(self.size)
    }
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

/// A name for addresses, made the way Django makes it.
pub fn slugify(s: &str) -> String {
    let kept: String = crate::names::fold(s)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-') || c.is_whitespace())
        .collect();
    let words: Vec<&str> = kept
        .split(|c: char| c == '-' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .collect();
    words.join("-").trim_matches(['-', '_']).to_string()
}

pub fn row_str(r: &Row, c: &str) -> Value {
    r.try_get::<Option<String>, _>(c)
        .ok()
        .flatten()
        .map(Value::String)
        .unwrap_or(Value::Null)
}
pub fn row_i(r: &Row, c: &str) -> Value {
    r.try_get::<Option<i64>, _>(c)
        .ok()
        .flatten()
        .map(Value::from)
        .unwrap_or(Value::Null)
}
pub fn row_b(r: &Row, c: &str) -> Value {
    Value::Bool(r.try_get::<i64, _>(c).unwrap_or(0) != 0)
}

/// permissions object for an owned object: {view:{users,groups}, change:{users,groups}}
pub async fn perms_json(pool: &crate::sql::Pool, kind: &str, id: i64) -> ApiResult<Value> {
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

/// Who owns something and who else sees it is up to its owner: refuses a request that changes either and comes from
/// someone it was only shared with. Clients send whole objects back, so unchanged values are fine.
pub async fn guard_sharing(
    pool: &crate::sql::Pool,
    u: &crate::auth::AuthUser,
    kind: &str,
    table: &str,
    id: i64,
    body: &Value,
) -> ApiResult<()> {
    let (owner, perms) = (body.get("owner"), body.get("set_permissions"));
    if owner.is_none() && perms.is_none() {
        return Ok(());
    }
    let Some(r) = crate::sql::query(format!(
        "SELECT t.owner_id, {} AS mine FROM {table} t WHERE t.id = ?",
        u.owned("t")
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?
    else {
        return Err(ApiError::not_found());
    };
    if r.get::<i64, _>("mine") != 0 {
        return Ok(());
    }
    let mut same = owner.is_none_or(|o| o.as_i64() == r.get::<Option<i64>, _>("owner_id"));
    if let Some(new) = perms {
        let cur = perms_json(pool, kind, id).await?;
        let ids = |v: &Value, perm: &str, key: &str| -> std::collections::BTreeSet<i64> {
            v[perm][key]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
                .unwrap_or_default()
        };
        for perm in ["view", "change"] {
            for key in ["users", "groups"] {
                same &= ids(&cur, perm, key) == ids(new, perm, key);
            }
        }
    }
    if same {
        Ok(())
    } else {
        Err(ApiError::Detail(
            axum::http::StatusCode::FORBIDDEN,
            "Only the owner can change the owner and the permissions.".into(),
        ))
    }
}

/// A text from a request. Anything that is none is refused: taken for an empty one it would erase what is there.
pub fn text_in(field: &str, v: &Value) -> ApiResult<String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Null => Err(ApiError::field(field, "This field may not be null.")),
        _ => Err(ApiError::field(field, "Not a valid string.")),
    }
}

/// The number of an object in a request: 5, or "5" as some clients send it.
fn number(v: &Value) -> Option<i64> {
    match v {
        Value::String(s) => s.parse().ok(),
        v => v.as_i64(),
    }
}

/// The number of an object, or `null` for none. Anything else is refused: taken for none it would take away what is there.
pub fn id_in(field: &str, v: &Value) -> ApiResult<Option<i64>> {
    match v {
        Value::Null => Ok(None),
        v => number(v)
            .map(Some)
            .ok_or_else(|| ApiError::field(field, "Incorrect type. Expected pk value.")),
    }
}

/// Numbers of objects. One that is none makes the list a wrong one, not a shorter one.
pub fn ids_in(field: &str, v: &Value) -> ApiResult<Vec<i64>> {
    v.as_array()
        .ok_or_else(|| ApiError::field(field, "Expected a list of items."))?
        .iter()
        .map(|v| number(v).ok_or_else(|| ApiError::field(field, "A valid integer is required.")))
        .collect()
}

/// Yes or no, in the ways clients write it. `None` if the request says nothing about it.
pub fn flag_in(field: &str, v: &Value) -> ApiResult<Option<bool>> {
    match v {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(*b)),
        Value::String(s) if s.eq_ignore_ascii_case("true") => Ok(Some(true)),
        Value::String(s) if s.eq_ignore_ascii_case("false") => Ok(Some(false)),
        v if *v == 1 => Ok(Some(true)),
        v if *v == 0 => Ok(Some(false)),
        _ => Err(ApiError::field(field, "Must be a valid boolean.")),
    }
}

/// A name from a request, which cannot be blank.
pub fn name_in(v: &Value) -> ApiResult<String> {
    match text_in("name", v)?.trim() {
        "" => Err(ApiError::field("name", "This field may not be blank.")),
        n => Ok(n.to_string()),
    }
}

/// Who is to own something. Only `null` means nobody: what nobody owns is seen by everybody, so anything that is no user is
/// refused and not taken for that.
pub async fn owner_in(pool: &crate::sql::Pool, v: &Value) -> ApiResult<Option<i64>> {
    let id = id_in("owner", v)?;
    known(pool, "owner", "users", id.as_slice()).await?;
    Ok(id)
}

async fn known(pool: &crate::sql::Pool, field: &str, table: &str, ids: &[i64]) -> ApiResult<()> {
    let there: Vec<i64> = crate::sql::scalar(format!("SELECT id FROM {table} WHERE id {IN_IDS}"))
        .bind(id_list(ids))
        .fetch_all(pool)
        .await?;
    match ids.iter().find(|i| !there.contains(i)) {
        Some(i) => Err(ApiError::field(
            field,
            &format!("Invalid pk \"{i}\" - object does not exist."),
        )),
        None => Ok(()),
    }
}

/// Permission, kind of subject and who, of a `set_permissions` body.
type Shares = Vec<(&'static str, &'static str, Vec<i64>)>;

fn shares(sp: &Value) -> ApiResult<Shares> {
    let wrong = |what: &str| ApiError::field("set_permissions", what);
    if !sp.is_object() && !sp.is_null() {
        return Err(wrong("Invalid data. Expected a dictionary."));
    }
    let mut out = vec![];
    for perm in ["view", "change"] {
        let of = &sp[perm];
        if !of.is_object() && !of.is_null() {
            return Err(wrong("Invalid data. Expected a dictionary."));
        }
        for (subject, key) in [("user", "users"), ("group", "groups")] {
            let ids = match &of[key] {
                Value::Null => vec![],
                Value::Array(a) => a
                    .iter()
                    .map(number)
                    .collect::<Option<Vec<i64>>>()
                    .ok_or_else(|| wrong("A valid integer is required."))?,
                _ => return Err(wrong("Expected a list of items.")),
            };
            out.push((perm, subject, ids));
        }
    }
    Ok(out)
}

/// Whether a `set_permissions` body can be taken: before anything else of a request is done.
pub async fn check_perms(pool: &crate::sql::Pool, sp: Option<&Value>) -> ApiResult<()> {
    for (_, subject, ids) in shares(sp.unwrap_or(&Value::Null))? {
        let table = if subject == "user" { "users" } else { "groups" };
        known(pool, "set_permissions", table, &ids).await?;
    }
    Ok(())
}

/// Replace object permissions from `set_permissions` body.
pub async fn set_perms(pool: &crate::sql::Pool, kind: &str, id: i64, sp: &Value) -> ApiResult<()> {
    let mut tx = pool.begin().await?;
    share(&mut tx, kind, &[id], sp, false).await?;
    tx.commit().await?;
    Ok(())
}

/// Share these objects as `sp` says, a `set_permissions` body; with `merge`, those who have access already keep it.
pub async fn share(
    tx: &mut crate::sql::Conn,
    kind: &str,
    ids: &[i64],
    sp: &Value,
    merge: bool,
) -> ApiResult<()> {
    let (list, shares) = (id_list(ids), shares(sp)?);
    if !merge {
        crate::sql::query(format!(
            "DELETE FROM object_perms WHERE object_type = ? AND object_id {IN_IDS}"
        ))
        .bind(kind)
        .bind(&list)
        .execute(&mut *tx)
        .await?;
    }
    for (perm, subject, who) in shares {
        crate::sql::query("INSERT OR IGNORE INTO object_perms (object_type, object_id, subject_type, subject_id, perm) SELECT ?, o.value, ?, w.value, ? FROM json_each(?) o, json_each(?) w")
            .bind(kind).bind(subject).bind(perm).bind(&list).bind(id_list(&who)).execute(&mut *tx).await?;
    }
    Ok(())
}

pub fn obj(v: &Value) -> ApiResult<&Map<String, Value>> {
    v.as_object()
        .ok_or_else(|| ApiError::bad("Invalid data. Expected a dictionary."))
}
