//! Thin wrappers over sqlx for SQL assembled at runtime.
//! Every dynamic fragment in this codebase is either a fixed identifier from our own code, a
//! `?` placeholder list, or integers produced by our permission helpers; user-supplied values
//! are always bound parameters, never interpolated.
use sqlx::{AssertSqlSafe, Sqlite, sqlite::SqliteArguments};

pub fn query(sql: impl AsRef<str>) -> sqlx::query::Query<'static, Sqlite, SqliteArguments> {
    sqlx::query(AssertSqlSafe(sql.as_ref().to_string()))
}

pub fn scalar<O>(
    sql: impl AsRef<str>,
) -> sqlx::query::QueryScalar<'static, Sqlite, O, SqliteArguments>
where
    (O,): for<'r> sqlx::FromRow<'r, sqlx::sqlite::SqliteRow>,
    O: Send + Unpin,
{
    sqlx::query_scalar(AssertSqlSafe(sql.as_ref().to_string()))
}
