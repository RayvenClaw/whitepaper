use crate::sql::{self, Pool};
use anyhow::{Result, bail};
use sha2::{Digest, Sha384};
use std::path::Path;

include!(concat!(env!("OUT_DIR"), "/migrations.rs"));

pub async fn connect(path: &Path) -> Result<Pool> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let pool = Pool::connect(path).await?;
    snapshot_before_migrate(&pool, path).await?;
    migrate(&pool).await?;
    Ok(pool)
}

fn checksum(sql: &str) -> Vec<u8> {
    Sha384::digest(sql.as_bytes()).to_vec()
}

/// Applies pending migrations in order, each in its own transaction. The bookkeeping table keeps
/// the layout (and SHA-384 checksums) of the one earlier releases created, so existing
/// databases carry over unchanged.
async fn migrate(pool: &Pool) -> Result<()> {
    sql::query(
        "CREATE TABLE IF NOT EXISTS _sqlx_migrations (
            version BIGINT PRIMARY KEY, description TEXT NOT NULL,
            installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
            success BOOLEAN NOT NULL, checksum BLOB NOT NULL, execution_time BIGINT NOT NULL)",
    )
    .execute(pool)
    .await?;
    let applied: Vec<(i64, Vec<u8>)> =
        sql::query_as("SELECT version, checksum FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await?;
    for (version, desc, body) in MIGRATIONS {
        if let Some((_, sum)) = applied.iter().find(|(v, _)| v == version) {
            if *sum != checksum(body) {
                bail!("migration {version} was modified after it was applied");
            }
            continue;
        }
        if applied.iter().any(|(v, _)| v > version) {
            bail!("migration {version} is missing from the database but later ones are applied");
        }
        let started = std::time::Instant::now();
        let mut tx = pool.begin().await?;
        let body: &'static str = body;
        tx.exec_batch(body).await?;
        sql::query(
            "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (?,?,1,?,?)",
        )
        .bind(version)
        .bind(*desc)
        .bind(checksum(body))
        .bind(started.elapsed().as_nanos() as i64)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        tracing::info!("applied migration {version}: {desc}");
    }
    Ok(())
}

/// Automatic pre-migration snapshot: only when pending migrations exist on a non-empty database.
async fn snapshot_before_migrate(pool: &Pool, path: &Path) -> Result<()> {
    let has_tables: i64 =
        sql::scalar("SELECT count(*) FROM sqlite_master WHERE name = '_sqlx_migrations'")
            .fetch_one(pool)
            .await?;
    if has_tables == 0 {
        return Ok(());
    }
    let applied: i64 = sql::scalar("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(pool)
        .await?;
    if applied < MIGRATIONS.len() as i64 {
        let dest = path.with_extension(format!(
            "db.pre-migration-{}",
            chrono::Utc::now().format("%Y%m%d%H%M%S")
        ));
        sql::query(format!(
            "VACUUM INTO '{}'",
            dest.display().to_string().replace('\'', "''")
        ))
        .execute(pool)
        .await?;
        tracing::info!("pre-migration snapshot written to {}", dest.display());
    }
    Ok(())
}
