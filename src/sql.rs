//! A small async SQLite layer on top of rusqlite.
//!
//! Every statement runs on tokio's blocking pool against one of a handful of pooled connections.
//! The surface mirrors what the rest of the code needs: `query(..).bind(..).fetch_all(&pool)`,
//! typed scalars and tuples, transactions, and owned rows with by-name column access.
//! Dynamic SQL fragments in this codebase are fixed identifiers from our own code, `?` placeholder
//! lists, or integers from our permission helpers; user-supplied values are always bound.
use anyhow::{Result, anyhow};
use rusqlite::{functions::FunctionFlags, params_from_iter, types::Value as Sv};
use std::{
    future::Future,
    marker::PhantomData,
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub use rusqlite::types::Value;

/// Connections for reading. There is one more for writing.
const POOL_SIZE: usize = 8;
/// How long a change waits for those before it.
const PATIENCE: Duration = Duration::from_secs(30);

// ---- pool and connections --------------------------------------------------------------------------
struct PoolInner {
    path: PathBuf,
    idle: Mutex<Vec<rusqlite::Connection>>,
    sem: Arc<Semaphore>,
    /// SQLite lets one write at a time. Those who wait for their turn wait here and hold no connection: otherwise they would
    /// have them all, and the one whose turn it is could not go on when it needs to look something up.
    writer: Arc<Semaphore>,
}

#[derive(Clone)]
pub struct Pool(Arc<PoolInner>);

/// A checked-out connection; returns to the pool when dropped.
pub struct Conn {
    c: Option<rusqlite::Connection>,
    pool: Arc<PoolInner>,
    _permit: OwnedSemaphorePermit,
}

fn open(path: &Path) -> rusqlite::Result<rusqlite::Connection> {
    let c = rusqlite::Connection::open(path)?;
    c.busy_timeout(std::time::Duration::from_secs(10))?;
    c.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;",
    )?;
    c.create_collation(crate::names::COLLATION, crate::names::compare)?;
    crate::names::like_for_all_letters(&c)?;
    let steady = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    c.create_scalar_function("with_split_words", 1, steady, |a| {
        Ok(crate::search::with_split_words(a.get_raw(0).as_str()?).into_owned())
    })?;
    c.set_prepared_statement_cache_capacity(64);
    Ok(c)
}

/// Now, the way times are stored and answered: to the microsecond, as paperless-ngx has them. Some programs cannot read more.
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, false)
}

impl Pool {
    /// Opens (creating if needed) the database file and verifies it can be used.
    pub async fn connect(path: &Path) -> Result<Pool> {
        let p = path.to_path_buf();
        let first = tokio::task::spawn_blocking(move || open(&p)).await??;
        Ok(Pool(Arc::new(PoolInner {
            path: path.to_path_buf(),
            idle: Mutex::new(vec![first]),
            sem: Arc::new(Semaphore::new(POOL_SIZE)),
            writer: Arc::new(Semaphore::new(1)),
        })))
    }

    pub async fn acquire(&self) -> Result<Conn> {
        let permit = self.0.sem.clone().acquire_owned().await?;
        self.with(permit).await
    }

    /// The connection for changes, once nobody else has it.
    async fn writer(&self) -> Result<Conn> {
        let turn = self.0.writer.clone().acquire_owned();
        let permit = tokio::time::timeout(PATIENCE, turn)
            .await
            .map_err(|_| anyhow!("the database is busy with another change"))??;
        self.with(permit).await
    }

    async fn with(&self, permit: OwnedSemaphorePermit) -> Result<Conn> {
        let idle = self.0.idle.lock().unwrap().pop();
        let c = match idle {
            Some(c) => c,
            None => {
                let p = self.0.path.clone();
                tokio::task::spawn_blocking(move || open(&p)).await??
            }
        };
        Ok(Conn {
            c: Some(c),
            pool: self.0.clone(),
            _permit: permit,
        })
    }

    /// Starts a write transaction (`BEGIN IMMEDIATE`, so lock contention shows up at the start).
    pub async fn begin(&self) -> Result<Tx> {
        let mut conn = self.writer().await?;
        conn.run(|c| c.execute_batch("BEGIN IMMEDIATE")).await?;
        Ok(Tx { conn, open: true })
    }
}

impl Conn {
    /// Runs several `;`-separated statements.
    pub async fn exec_batch(&mut self, sql: &'static str) -> Result<()> {
        self.run(move |c| c.execute_batch(sql)).await
    }

    /// Runs many statements in one go, which is much faster than one by one: it keeps a transaction short.
    pub async fn execute_all(&mut self, all: Vec<Query>) -> Result<()> {
        self.run(move |c| {
            for q in all {
                c.prepare_cached(&q.sql)?
                    .execute(params_from_iter(q.args))?;
            }
            Ok(())
        })
        .await
    }

    async fn run<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<R> + Send + 'static,
    ) -> Result<R> {
        let c = self
            .c
            .take()
            .ok_or_else(|| anyhow!("database connection lost"))?;
        let (c, r) = tokio::task::spawn_blocking(move || {
            let r = f(&c);
            (c, r)
        })
        .await?;
        self.c = Some(c);
        Ok(r?)
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        if let Some(c) = self.c.take() {
            self.pool.idle.lock().unwrap().push(c);
        }
    }
}

/// An open transaction; rolls back when dropped without `commit`.
pub struct Tx {
    conn: Conn,
    open: bool,
}

impl Tx {
    pub async fn commit(mut self) -> Result<()> {
        self.conn.run(|c| c.execute_batch("COMMIT")).await?;
        self.open = false;
        Ok(())
    }
}
impl Deref for Tx {
    type Target = Conn;
    fn deref(&self) -> &Conn {
        &self.conn
    }
}
impl DerefMut for Tx {
    fn deref_mut(&mut self) -> &mut Conn {
        &mut self.conn
    }
}
impl Drop for Tx {
    fn drop(&mut self) {
        if self.open
            && let Some(c) = &self.conn.c
        {
            let _ = c.execute_batch("ROLLBACK");
        }
    }
}

// ---- executors -------------------------------------------------------------------------------------
pub trait Executor: Send {
    /// For statements that change something.
    fn change<R: Send + 'static>(
        self,
        f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<R> + Send + 'static,
    ) -> impl Future<Output = Result<R>> + Send;
    fn run<R: Send + 'static>(
        self,
        f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<R> + Send + 'static,
    ) -> impl Future<Output = Result<R>> + Send;
}
impl Executor for &Pool {
    async fn change<R: Send + 'static>(
        self,
        f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<R> + Send + 'static,
    ) -> Result<R> {
        self.writer().await?.run(f).await
    }
    async fn run<R: Send + 'static>(
        self,
        f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<R> + Send + 'static,
    ) -> Result<R> {
        self.acquire().await?.run(f).await
    }
}
impl Executor for &mut Conn {
    async fn change<R: Send + 'static>(
        self,
        f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<R> + Send + 'static,
    ) -> Result<R> {
        Conn::run(self, f).await
    }
    async fn run<R: Send + 'static>(
        self,
        f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<R> + Send + 'static,
    ) -> Result<R> {
        Conn::run(self, f).await
    }
}

fn owned(v: rusqlite::types::ValueRef<'_>) -> Value {
    use rusqlite::types::ValueRef as V;
    match v {
        V::Null => Sv::Null,
        V::Integer(i) => Sv::Integer(i),
        V::Real(f) => Sv::Real(f),
        V::Text(t) => Sv::Text(String::from_utf8_lossy(t).into_owned()),
        V::Blob(b) => Sv::Blob(b.to_vec()),
    }
}

// ---- values, rows ----------------------------------------------------------------------------------
pub trait ToValue {
    fn to_value(&self) -> Value;
}
impl ToValue for i64 {
    fn to_value(&self) -> Value {
        Sv::Integer(*self)
    }
}
impl ToValue for i32 {
    fn to_value(&self) -> Value {
        Sv::Integer(*self as i64)
    }
}
impl ToValue for u32 {
    fn to_value(&self) -> Value {
        Sv::Integer(*self as i64)
    }
}
impl ToValue for usize {
    fn to_value(&self) -> Value {
        Sv::Integer(*self as i64)
    }
}
impl ToValue for bool {
    fn to_value(&self) -> Value {
        Sv::Integer(*self as i64)
    }
}
impl ToValue for f64 {
    fn to_value(&self) -> Value {
        Sv::Real(*self)
    }
}
impl ToValue for f32 {
    fn to_value(&self) -> Value {
        Sv::Real(*self as f64)
    }
}
impl ToValue for str {
    fn to_value(&self) -> Value {
        Sv::Text(self.to_string())
    }
}
impl ToValue for String {
    fn to_value(&self) -> Value {
        Sv::Text(self.clone())
    }
}
impl ToValue for [u8] {
    fn to_value(&self) -> Value {
        Sv::Blob(self.to_vec())
    }
}
impl ToValue for Vec<u8> {
    fn to_value(&self) -> Value {
        Sv::Blob(self.clone())
    }
}
impl<T: ToValue + ?Sized> ToValue for &T {
    fn to_value(&self) -> Value {
        (**self).to_value()
    }
}
impl<T: ToValue> ToValue for Option<T> {
    fn to_value(&self) -> Value {
        self.as_ref().map_or(Sv::Null, T::to_value)
    }
}

pub trait Decode<'r>: Sized {
    fn decode(v: &'r Value) -> Result<Self>;
}
/// Owned decoding (everything but borrowed strings).
pub trait FromValue: Sized {
    fn from_value(v: &Value) -> Result<Self>;
}
impl<'r, T: FromValue> Decode<'r> for T {
    fn decode(v: &'r Value) -> Result<T> {
        T::from_value(v)
    }
}
impl<'r> Decode<'r> for &'r str {
    fn decode(v: &'r Value) -> Result<&'r str> {
        match v {
            Sv::Text(s) => Ok(s),
            other => Err(anyhow!("expected text, found {other:?}")),
        }
    }
}
impl FromValue for i64 {
    fn from_value(v: &Value) -> Result<i64> {
        match v {
            Sv::Integer(i) => Ok(*i),
            other => Err(anyhow!("expected integer, found {other:?}")),
        }
    }
}
impl FromValue for i32 {
    fn from_value(v: &Value) -> Result<i32> {
        Ok(i32::try_from(i64::from_value(v)?)?)
    }
}
impl FromValue for bool {
    fn from_value(v: &Value) -> Result<bool> {
        Ok(i64::from_value(v)? != 0)
    }
}
impl FromValue for f64 {
    fn from_value(v: &Value) -> Result<f64> {
        match v {
            Sv::Real(f) => Ok(*f),
            Sv::Integer(i) => Ok(*i as f64),
            other => Err(anyhow!("expected real, found {other:?}")),
        }
    }
}
impl FromValue for String {
    fn from_value(v: &Value) -> Result<String> {
        match v {
            Sv::Text(s) => Ok(s.clone()),
            other => Err(anyhow!("expected text, found {other:?}")),
        }
    }
}
impl FromValue for Vec<u8> {
    fn from_value(v: &Value) -> Result<Vec<u8>> {
        match v {
            Sv::Blob(b) => Ok(b.clone()),
            Sv::Text(s) => Ok(s.as_bytes().to_vec()),
            other => Err(anyhow!("expected blob, found {other:?}")),
        }
    }
}
impl<T: FromValue> FromValue for Option<T> {
    fn from_value(v: &Value) -> Result<Option<T>> {
        match v {
            Sv::Null => Ok(None),
            v => T::from_value(v).map(Some),
        }
    }
}

/// How a column is addressed: by name or by position.
pub trait Idx {
    fn index(&self, row: &Row) -> Option<usize>;
}
impl Idx for &str {
    fn index(&self, row: &Row) -> Option<usize> {
        row.cols.iter().position(|c| c == self)
    }
}
impl Idx for usize {
    fn index(&self, row: &Row) -> Option<usize> {
        (*self < row.vals.len()).then_some(*self)
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    cols: Arc<[String]>,
    vals: Vec<Value>,
}

impl Row {
    pub fn try_get<'r, T: Decode<'r>, I: Idx>(&'r self, i: I) -> Result<T> {
        let ix = i
            .index(self)
            .ok_or_else(|| anyhow!("no such column in result"))?;
        T::decode(&self.vals[ix])
    }
    /// Like `try_get`, but panics on a missing column or type mismatch (a bug in the query).
    pub fn get<'r, T: Decode<'r>, I: Idx>(&'r self, i: I) -> T {
        self.try_get(i)
            .unwrap_or_else(|e| panic!("row decode: {e}"))
    }
}

/// Rows decoded positionally into tuples.
pub trait TupleRow: Sized {
    fn from_row(r: &Row) -> Result<Self>;
}
macro_rules! tuple_row {
    ($($t:ident $i:tt),+) => {
        impl<$($t: FromValue),+> TupleRow for ($($t,)+) {
            fn from_row(r: &Row) -> Result<Self> { Ok(($(r.try_get::<$t, _>($i)?,)+)) }
        }
    };
}
tuple_row!(A 0);
tuple_row!(A 0, B 1);
tuple_row!(A 0, B 1, C 2);
tuple_row!(A 0, B 1, C 2, D 3);
tuple_row!(A 0, B 1, C 2, D 3, E 4);

// ---- queries ---------------------------------------------------------------------------------------
#[derive(Debug, Clone, Copy)]
pub struct ExecResult {
    rows: u64,
    last_id: i64,
}
impl ExecResult {
    pub fn rows_affected(&self) -> u64 {
        self.rows
    }
    pub fn last_insert_rowid(&self) -> i64 {
        self.last_id
    }
}

pub struct Query {
    sql: String,
    args: Vec<Value>,
}

pub fn query(sql: impl AsRef<str>) -> Query {
    Query {
        sql: sql.as_ref().to_string(),
        args: Vec::new(),
    }
}

impl Query {
    pub fn bind(mut self, v: impl ToValue) -> Self {
        self.args.push(v.to_value());
        self
    }

    pub async fn execute<E: Executor>(self, e: E) -> Result<ExecResult> {
        e.change(move |c| {
            let mut st = c.prepare_cached(&self.sql)?;
            let rows = if st.column_count() == 0 {
                st.execute(params_from_iter(self.args))? as u64
            } else {
                // statements such as PRAGMA return rows; drain them
                let mut r = st.query(params_from_iter(self.args))?;
                while r.next()?.is_some() {}
                0
            };
            Ok(ExecResult {
                rows,
                last_id: c.last_insert_rowid(),
            })
        })
        .await
    }

    async fn fetch<E: Executor>(self, e: E, limit: usize) -> Result<Vec<Row>> {
        // `UPDATE … RETURNING` answers with rows, too
        let changes = !["SELECT", "WITH", "PRAGMA"]
            .iter()
            .any(|w| self.sql.trim_start().starts_with(w));
        let read = move |c: &rusqlite::Connection| {
            let mut st = c.prepare_cached(&self.sql)?;
            let cols: Arc<[String]> = st.column_names().map(str::to_string).collect();
            let n = cols.len();
            let mut rows = st.query(params_from_iter(self.args))?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                let vals = (0..n)
                    .map(|i| r.get_ref(i).map(owned))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                out.push(Row {
                    cols: cols.clone(),
                    vals,
                });
                if out.len() >= limit {
                    break;
                }
            }
            Ok(out)
        };
        if changes {
            e.change(read).await
        } else {
            e.run(read).await
        }
    }

    pub async fn fetch_all<E: Executor>(self, e: E) -> Result<Vec<Row>> {
        self.fetch(e, usize::MAX).await
    }
    pub async fn fetch_optional<E: Executor>(self, e: E) -> Result<Option<Row>> {
        Ok(self.fetch(e, 1).await?.pop())
    }
    pub async fn fetch_one<E: Executor>(self, e: E) -> Result<Row> {
        self.fetch_optional(e)
            .await?
            .ok_or_else(|| anyhow!("query returned no rows"))
    }
}

/// A query decoding its first column.
pub struct Scalar<O>(Query, PhantomData<fn() -> O>);
pub fn scalar<O: FromValue>(sql: impl AsRef<str>) -> Scalar<O> {
    Scalar(query(sql), PhantomData)
}
impl<O: FromValue> Scalar<O> {
    pub fn bind(mut self, v: impl ToValue) -> Self {
        self.0 = self.0.bind(v);
        self
    }
    pub async fn fetch_all<E: Executor>(self, e: E) -> Result<Vec<O>> {
        self.0
            .fetch_all(e)
            .await?
            .iter()
            .map(|r| r.try_get(0usize))
            .collect()
    }
    pub async fn fetch_optional<E: Executor>(self, e: E) -> Result<Option<O>> {
        self.0
            .fetch_optional(e)
            .await?
            .map(|r| r.try_get(0usize))
            .transpose()
    }
    pub async fn fetch_one<E: Executor>(self, e: E) -> Result<O> {
        self.0.fetch_one(e).await?.try_get(0usize)
    }
}

/// A query decoding each row into a tuple.
pub struct QueryAs<T>(Query, PhantomData<fn() -> T>);
pub fn query_as<T: TupleRow>(sql: impl AsRef<str>) -> QueryAs<T> {
    QueryAs(query(sql), PhantomData)
}
impl<T: TupleRow> QueryAs<T> {
    pub fn bind(mut self, v: impl ToValue) -> Self {
        self.0 = self.0.bind(v);
        self
    }
    pub async fn fetch_all<E: Executor>(self, e: E) -> Result<Vec<T>> {
        self.0.fetch_all(e).await?.iter().map(T::from_row).collect()
    }
    pub async fn fetch_optional<E: Executor>(self, e: E) -> Result<Option<T>> {
        self.0
            .fetch_optional(e)
            .await?
            .as_ref()
            .map(T::from_row)
            .transpose()
    }
    #[cfg(test)]
    pub async fn fetch_one<E: Executor>(self, e: E) -> Result<T> {
        T::from_row(&self.0.fetch_one(e).await?)
    }
}
