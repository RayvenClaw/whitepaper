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
    if let Err(e) = drop_old_snapshots(path) {
        tracing::warn!("cannot tidy up old snapshots of the database: {e}");
    }
    Ok(pool)
}

/// Snapshots kept from before updates: that of the last one, and the one before in case it was not noticed at once.
const SNAPSHOTS: usize = 2;
fn drop_old_snapshots(path: &Path) -> std::io::Result<()> {
    let (Some(dir), Some(stem)) = (path.parent(), path.file_stem().and_then(|s| s.to_str())) else {
        return Ok(());
    };
    let start = format!("{stem}.db.pre-migration-");
    let mut all: Vec<_> = std::fs::read_dir(dir)?
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.starts_with(&start))
        })
        .map(|e| e.path())
        .collect();
    // the time is in the name
    all.sort();
    let old = all.len().saturating_sub(SNAPSHOTS);
    all.into_iter().take(old).try_for_each(std::fs::remove_file)
}

fn checksum(sql: &str) -> Vec<u8> {
    Sha384::digest(sql.as_bytes()).to_vec()
}

/// Applies pending migrations in order, each in its own transaction. The bookkeeping table keeps
/// the layout (and SHA-384 checksums) of the one earlier releases created, so existing
/// databases carry over unchanged.
async fn migrate(pool: &Pool) -> Result<()> {
    migrate_with(pool, MIGRATIONS).await
}

async fn migrate_with(pool: &Pool, migrations: &[(i64, &'static str, &'static str)]) -> Result<()> {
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
    for (version, desc, body) in migrations {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_older_database_is_updated_and_old_snapshots_go() {
        let dir = std::env::temp_dir().join(format!("wp-db-{}", uuid::Uuid::new_v4()));
        let path = dir.join("whitepaper.db");
        std::fs::create_dir_all(&dir).unwrap();
        for day in ["20250101000000", "20250201000000", "20250301000000"] {
            std::fs::write(dir.join(format!("whitepaper.db.pre-migration-{day}")), "").unwrap();
        }
        std::fs::write(dir.join("other.db"), "").unwrap();
        // as the release before this one left it, with a document
        let pool = Pool::connect(&path).await.unwrap();
        let all = MIGRATIONS;
        migrate_with(&pool, &all[..all.len() - 1]).await.unwrap();
        sql::query("INSERT INTO documents (title, content, mime_type, checksum, created, modified, added) VALUES ('t', 'four', 'text/plain', 'c', '2025-01-01', 'm', 'a')")
            .execute(&pool)
            .await
            .unwrap();
        drop(pool);
        let pool = connect(&path).await.unwrap();
        let version: i64 = sql::scalar("SELECT max(version) FROM _sqlx_migrations")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(version, all.last().unwrap().0);
        // the lists and the statistics are answered from the indexes made for them
        for (query, index) in [
            (
                "SELECT d.id FROM documents d WHERE d.deleted_at IS NULL AND 1=1 ORDER BY d.created DESC, d.id DESC",
                "documents_by_created",
            ),
            (
                "SELECT d.id FROM documents d WHERE d.deleted_at IS NULL AND 1=1 ORDER BY d.added DESC, d.id DESC",
                "documents_by_added",
            ),
            (
                "SELECT mime_type, count(*) AS n, sum(length(content)) AS chars FROM documents d WHERE d.deleted_at IS NULL AND 1=1 GROUP BY mime_type",
                "documents_facts",
            ),
        ] {
            let plan = sql::query(format!("EXPLAIN QUERY PLAN {query}"))
                .fetch_all(&pool)
                .await
                .unwrap();
            let plan: Vec<String> = plan.iter().map(|r| r.get("detail")).collect();
            // one step, without sorting
            assert!(plan.len() == 1 && plan[0].contains(index), "{plan:?}");
        }
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.contains("pre-migration") || n == "other.db")
            .collect();
        left.sort();
        assert_eq!(left.len(), 3, "{left:?}");
        assert_eq!(left[0], "other.db");
        assert!(left[1].ends_with("20250301000000"), "{left:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
