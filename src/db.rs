use anyhow::Result;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use std::path::Path;

pub async fn connect(path: &Path) -> Result<SqlitePool> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let opts = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(std::time::Duration::from_secs(10));
    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(opts)
        .await?;
    snapshot_before_migrate(&pool, path).await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

/// Automatic pre-migration snapshot: only when pending migrations exist on a non-empty database.
async fn snapshot_before_migrate(pool: &SqlitePool, path: &Path) -> Result<()> {
    let has_tables: i64 =
        crate::sql::scalar("SELECT count(*) FROM sqlite_master WHERE name = '_sqlx_migrations'")
            .fetch_one(pool)
            .await?;
    if has_tables == 0 {
        return Ok(());
    }
    let applied: i64 = crate::sql::scalar("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(pool)
        .await?;
    let total = sqlx::migrate!("./migrations").iter().count() as i64;
    if applied < total {
        let dest = path.with_extension(format!(
            "db.pre-migration-{}",
            chrono::Utc::now().format("%Y%m%d%H%M%S")
        ));
        crate::sql::query(format!(
            "VACUUM INTO '{}'",
            dest.display().to_string().replace('\'', "''")
        ))
        .execute(pool)
        .await?;
        tracing::info!("pre-migration snapshot written to {}", dest.display());
    }
    Ok(())
}
