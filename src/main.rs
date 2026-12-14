#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod api;
mod auth;
mod classifier;
mod config;
mod db;
mod error;
mod files;
mod ingest;
mod matching;
mod mfa;
mod migrate;
mod ocr;
mod pdfgen;
mod pdfops;
mod render;
mod search;
mod sql;
mod state;
mod ui;

use anyhow::Result;
use axum::{Router, extract::Request};
use clap::{Parser, Subcommand};
use state::AppState;
use std::sync::Arc;
use tower::Layer;

#[derive(Parser)]
#[command(
    name = "whitepaper",
    version,
    about = "Lean paperless-ngx compatible document archive"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the server (default)
    Serve,
    /// Import a paperless-ngx exporter bundle (or a whitepaper export)
    Import {
        dir: std::path::PathBuf,
        /// import even if checksums fail or the database is not empty
        #[arg(long)]
        force: bool,
    },
    /// Export all documents and metadata
    Export { dir: std::path::PathBuf },
    /// Internal: exit 0 when the local server answers /api/status/ (used by the container health check)
    #[command(hide = true)]
    Healthcheck,
    /// Rebuild the full-text index
    Reindex,
    /// Manage users
    User {
        #[command(subcommand)]
        action: UserCmd,
    },
}

#[derive(Subcommand)]
enum UserCmd {
    /// Create a superuser
    Create {
        username: String,
        #[arg(long, env = "WHITEPAPER_PASSWORD")]
        password: String,
    },
    /// Turn off a user's two-factor authentication (lost authenticator)
    ResetMfa { username: String },
    /// Set a user's password
    Passwd {
        username: String,
        #[arg(long, env = "WHITEPAPER_PASSWORD")]
        password: String,
    },
}

async fn state_from_env() -> Result<AppState> {
    let cfg = Arc::new(config::Config::from_env()?);
    for d in [
        cfg.originals_dir(),
        cfg.archive_dir(),
        cfg.thumbs_dir(),
        cfg.data_dir.join("tmp"),
    ] {
        std::fs::create_dir_all(d)?;
    }
    let pool = db::connect(&cfg.db_path()).await?;
    Ok(AppState {
        pool,
        cfg,
        wake: Arc::new(tokio::sync::Notify::new()),
    })
}

fn rewrite_slash(mut req: Request) -> Request {
    let path = req.uri().path();
    if path.starts_with("/api/") && !path.ends_with('/') {
        let pq = match req.uri().query() {
            Some(q) => format!("{path}/?{q}"),
            None => format!("{path}/"),
        };
        let mut parts = req.uri().clone().into_parts();
        parts.path_and_query = pq.parse().ok();
        if let Ok(u) = axum::http::Uri::from_parts(parts) {
            *req.uri_mut() = u;
        }
    }
    req
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();
    let cli = Cli::parse();
    match cli.cmd.unwrap_or(Cmd::Serve) {
        Cmd::Serve => {
            let st = state_from_env().await?;
            check_ocr(&st.cfg)?;
            auth::ensure_admin(&st.pool, &st.cfg).await?;
            ingest::spawn_background(st.clone());
            let app: Router = api::router(st.clone())
                .fallback(ui::serve)
                .layer(tower_http::compression::CompressionLayer::new())
                .layer(tower_http::trace::TraceLayer::new_for_http());
            let app = tower::util::MapRequestLayer::new(rewrite_slash).layer(app);
            let listener = tokio::net::TcpListener::bind(&st.cfg.bind).await?;
            tracing::info!("whitepaper {} listening on {}", st.cfg.version, st.cfg.bind);
            axum::serve(
                listener,
                axum::ServiceExt::<Request>::into_make_service(app),
            )
            .with_graceful_shutdown(shutdown_signal())
            .await?;
        }
        Cmd::Healthcheck => {
            let cfg = config::Config::from_env()?;
            let port = cfg.bind.rsplit(':').next().unwrap_or("8000").to_string();
            let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}")).await?;
            tokio::io::AsyncWriteExt::write_all(&mut s, b"GET /healthz HTTP/1.0\r\n\r\n").await?;
            let mut buf = String::new();
            tokio::io::AsyncReadExt::read_to_string(&mut s, &mut buf).await?;
            anyhow::ensure!(
                buf.starts_with("HTTP/1.0 200") || buf.starts_with("HTTP/1.1 200"),
                "unhealthy: {}",
                buf.lines().next().unwrap_or("")
            );
        }
        Cmd::Reindex => {
            let st = state_from_env().await?;
            println!(
                "reindexed {} documents",
                search::rebuild_all(&st.pool).await?
            );
        }
        Cmd::User { action } => {
            let st = state_from_env().await?;
            match action {
                UserCmd::Create { username, password } => {
                    auth::create_user(&st.pool, &username, &password, true).await?;
                    println!("created {username}");
                }
                UserCmd::ResetMfa { username } => {
                    let n = sqlx::query("DELETE FROM mfa_totp WHERE user_id = (SELECT id FROM users WHERE username = ?)").bind(&username).execute(&st.pool).await?.rows_affected();
                    println!(
                        "{}",
                        if n > 0 {
                            "two-factor authentication turned off"
                        } else {
                            "user has no two-factor authentication"
                        }
                    );
                }
                UserCmd::Passwd { username, password } => {
                    let n =
                        crate::sql::query("UPDATE users SET password_hash = ? WHERE username = ?")
                            .bind(auth::hash_password(&password)?)
                            .bind(&username)
                            .execute(&st.pool)
                            .await?
                            .rows_affected();
                    anyhow::ensure!(n > 0, "no such user");
                    // the old password is gone: end every session of that user
                    sqlx::query("DELETE FROM sessions WHERE user_id = (SELECT id FROM users WHERE username = ?)")
                        .bind(&username)
                        .execute(&st.pool)
                        .await?;
                    println!("password updated");
                }
            }
        }
        Cmd::Export { dir } => {
            let st = state_from_env().await?;
            migrate::export(&st, &dir).await?;
        }
        Cmd::Import { dir, force } => {
            let st = state_from_env().await?;
            migrate::import(&st, &dir, force).await?;
        }
    }
    Ok(())
}

/// A misspelt or missing OCR language is a configuration error worth failing fast on; a missing
/// Tesseract only disables text extraction (documents are still stored).
fn check_ocr(cfg: &config::Config) -> Result<()> {
    if cfg.ocr_mode == config::OcrMode::Off {
        return Ok(());
    }
    match ocr::installed_languages() {
        Err(e) => tracing::warn!("OCR disabled: {e:#}"),
        Ok(have) => {
            for l in cfg.ocr_language.split('+') {
                anyhow::ensure!(
                    have.iter().any(|h| h == l),
                    "PAPERLESS_OCR_LANGUAGE={:?}: language {l:?} is not installed; installed: {}",
                    cfg.ocr_language,
                    have.join(", ")
                );
            }
            tracing::info!("OCR: Tesseract, languages {}", cfg.ocr_language);
        }
    }
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
    tracing::info!("shutting down");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_paths_get_a_trailing_slash() {
        let r = |u: &str| {
            rewrite_slash(
                Request::builder()
                    .uri(u)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .uri()
            .to_string()
        };
        assert_eq!(r("/api/tags"), "/api/tags/");
        assert_eq!(r("/api/documents?page=2&x=1"), "/api/documents/?page=2&x=1");
        assert_eq!(r("/api/tags/"), "/api/tags/");
        assert_eq!(r("/assets/app.js"), "/assets/app.js");
    }
}
