#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod api;
mod auth;
mod backup;
mod classifier;
mod clean;
mod client;
// the app has it too; one source, so that a letter looks the same from both
#[path = "../mobile/core/src/compose.rs"]
mod compose;
mod config;
// the app's scanner takes creases out the same way
#[path = "../mobile/core/src/creases.rs"]
mod creases;
mod crops;
mod dates;
mod db;
mod enc;
mod error;
mod evaluate;
mod files;
mod filing;
mod import;
mod ingest;
mod looks;
mod matching;
mod mfa;
mod migrate;
mod mime;
// how names are sorted, in the app too
#[path = "../mobile/core/src/names.rs"]
mod names;
mod ocr;
mod pdfgen;
mod pdfops;
mod phone;
mod program;
mod render;
// where in a photo the sheet is, for the app's camera too
mod learn;
#[path = "../mobile/core/src/scene.rs"]
mod scene;
mod search;
mod sender;
mod serve;
mod sheet;
mod sql;
mod state;
mod thumbs;
mod tiffs;
mod ui;
mod unzip;
mod version;
mod zipw;

use anyhow::Result;
use axum::{
    Router,
    extract::Request,
    http::{Extensions, HeaderMap, HeaderValue, StatusCode, Version, header},
};
use clap::{Parser, Subcommand};
use state::AppState;
use std::{io::IsTerminal, net::SocketAddr, sync::Arc};
use tower::Layer;
use tower_http::compression::CompressionLayer;

#[derive(Parser)]
#[command(
    name = "whitepaper",
    version = version::VERSION,
    long_version = version::long(),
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
    /// Import a paperless-ngx export, a whitepaper export, or a backup file of the Android app
    ///
    /// Adds to what is here: accounts, labels and documents that exist already are kept and not imported twice.
    Import {
        /// directory with manifest.json, a ZIP file of it, or a whitepaper-phone-….tar.zst[.age] file
        #[arg(value_name = "DIR|FILE")]
        dir: std::path::PathBuf,
        /// file containing the passphrase of an encrypted backup file (or PAPERLESS_BACKUP_PASSPHRASE)
        #[arg(long)]
        passphrase_file: Option<std::path::PathBuf>,
        /// import even if files are missing (their documents are left out) or damaged
        #[arg(long)]
        force: bool,
    },
    /// Export all documents and metadata
    Export { dir: std::path::PathBuf },
    /// Internal: exit 0 when the local server answers /api/status/ (used by the container health check)
    #[command(hide = true)]
    Healthcheck,
    /// Create, list and verify backups (local archives or Proxmox Backup Server)
    Backup {
        #[command(subcommand)]
        action: BackupCmd,
    },
    /// Restore a backup into an empty directory (offline; point the server at it afterwards)
    Restore {
        /// local archive (.tar.zst or .tar.zst.age)
        #[arg(long, conflicts_with = "pbs_snapshot")]
        from: Option<std::path::PathBuf>,
        /// Proxmox Backup Server snapshot, e.g. host/whitepaper/2026-12-14T02:30:00Z
        #[arg(long)]
        pbs_snapshot: Option<String>,
        /// user@realm@host:datastore (or PAPERLESS_BACKUP_PBS_REPOSITORY)
        #[arg(long, env = "PAPERLESS_BACKUP_PBS_REPOSITORY")]
        repository: Option<String>,
        /// server certificate fingerprint (or PAPERLESS_BACKUP_PBS_FINGERPRINT)
        #[arg(long, env = "PAPERLESS_BACKUP_PBS_FINGERPRINT")]
        fingerprint: Option<String>,
        #[arg(long)]
        namespace: Option<String>,
        /// Proxmox encryption key file for encrypted snapshots
        #[arg(long)]
        keyfile: Option<std::path::PathBuf>,
        /// file containing the passphrase of an encrypted local archive (or PAPERLESS_BACKUP_PASSPHRASE)
        #[arg(long)]
        passphrase_file: Option<std::path::PathBuf>,
        /// target directory; receives data/ and media/
        #[arg(long)]
        to: std::path::PathBuf,
        /// overwrite existing files
        #[arg(long)]
        force: bool,
    },
    /// Rebuild the full-text index
    Reindex,
    /// Measure how well documents are filed by themselves, with your own ones
    ///
    /// Learns from the older documents, files the newest fifth as if they had just arrived, and compares that with how they
    /// are filed. Changes nothing, and nothing leaves this machine.
    Evaluate,
    /// List or remove phones that signed in with a key of their own (mutual TLS)
    Phone {
        #[command(subcommand)]
        action: PhoneCmd,
    },
    /// Manage users
    User {
        #[command(subcommand)]
        action: UserCmd,
    },
}

#[derive(Subcommand)]
enum BackupCmd {
    /// Run all enabled targets now
    Run {
        /// only "local" or "pbs"
        #[arg(long)]
        target: Option<String>,
    },
    /// List local archives and Proxmox snapshots
    List,
    /// Read an archive completely and check it against its manifest
    Verify {
        file: std::path::PathBuf,
        #[arg(long)]
        passphrase_file: Option<std::path::PathBuf>,
    },
    /// Manage the Proxmox client-side encryption key
    Key {
        #[command(subcommand)]
        action: KeyCmd,
    },
}

#[derive(Subcommand)]
enum KeyCmd {
    /// Create a key (printed once: store it safely, without it encrypted backups cannot be restored)
    Create,
    /// Show fingerprint and creation time
    Show,
    /// Import an existing Proxmox key file
    Import { file: std::path::PathBuf },
}

#[derive(Subcommand)]
enum PhoneCmd {
    /// List them, and this server's key as the app shows it
    List,
    /// Let a phone use the phone port that has just signed in: takes the code it shows, prints the number it asks for
    Approve { code: String },
    /// Shut a phone out, at once; "all" for every phone
    Remove { id: String },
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
    let st = AppState {
        pool,
        cfg,
        wake: Arc::new(tokio::sync::Notify::new()),
        import: Default::default(),
    };
    api::misc::load_config(&st).await?;
    Ok(st)
}

/// What gets smaller by compressing it: text. Documents, pictures and archives are compressed already, and without it the
/// browser knows how much of a download is still to come.
fn shrinks(_: StatusCode, _: Version, h: &HeaderMap, _: &Extensions) -> bool {
    let header = |n| h.get(n).and_then(|v: &HeaderValue| v.to_str().ok());
    let kind = header(header::CONTENT_TYPE).unwrap_or("");
    let small = header(header::CONTENT_LENGTH)
        .and_then(|n| n.parse::<u64>().ok())
        .is_some_and(|n| n < 512);
    !small
        && (kind.starts_with("text/")
            || kind.starts_with("application/json")
            || kind.starts_with("image/svg"))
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
        // colours are for people at a terminal; in a log they stand in the way of whatever reads it
        .with_ansi(std::io::stdout().is_terminal())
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
            if let Some(Err(e)) = st.cfg.filename_format().map(|f| files::check_template(&f)) {
                tracing::warn!("not all of the template for the names of files is understood: {e}");
            }
            auth::ensure_admin(&st.pool, &st.cfg).await?;
            api::import::clean_up(&st.cfg);
            ingest::spawn_background(st.clone());
            backup::spawn_scheduler(st.clone());
            phone::ensure_key(&st.pool, &st.cfg).await?;
            let layers = |app: Router| {
                app.layer(CompressionLayer::new().compress_when(shrinks))
                    .layer(tower_http::trace::TraceLayer::new_for_http())
            };
            let to_phones = |app: Router| {
                let app = tower::util::MapRequestLayer::new(rewrite_slash).layer(layers(app));
                axum::ServiceExt::<Request>::into_make_service_with_connect_info::<phone::PhoneKey>(
                    app,
                )
            };
            let phones = match &st.cfg.phone {
                Some(door) => {
                    let l = phone::listen(&st.pool, &st.cfg, door).await?;
                    tracing::info!(
                        "phone port (mTLS) listening on {} as {}",
                        door.bind,
                        door.url
                    );
                    Some((l, to_phones(phone::guarded(api::router(st.clone())))))
                }
                None => None,
            };
            let (tunnel, inside) = phone::tunnel(&st.cfg)?;
            let app = layers(api::router(st.clone()).merge(tunnel).fallback(ui::serve));
            let app = tower::util::MapRequestLayer::new(rewrite_slash).layer(app);
            let listener = axum::serve::ListenerExt::tap_io(
                tokio::net::TcpListener::bind(&st.cfg.bind).await?,
                |s| {
                    let _ = phone::keep_alive(s);
                },
            );
            tracing::info!(
                "whitepaper {}{} listening on {}",
                st.cfg.version,
                version::short_commit()
                    .map(|c| format!(" ({c})"))
                    .unwrap_or_default(),
                st.cfg.bind
            );
            let general = axum::serve(
                listener,
                axum::ServiceExt::<Request>::into_make_service_with_connect_info::<SocketAddr>(app),
            )
            .with_graceful_shutdown(shutdown_signal());
            let inside = axum::serve(inside, to_phones(phone::guarded(api::router(st.clone()))))
                .with_graceful_shutdown(shutdown_signal());
            let phones = async {
                match phones {
                    Some((l, app)) => {
                        axum::serve(l, app)
                            .with_graceful_shutdown(shutdown_signal())
                            .await
                    }
                    None => Ok(()),
                }
            };
            tokio::spawn(leave_in_time());
            tokio::try_join!(general.into_future(), inside.into_future(), phones)?;
        }
        Cmd::Healthcheck => {
            let cfg = config::Config::from_env()?;
            let mut s = tokio::net::TcpStream::connect(cfg.local_address()).await?;
            tokio::io::AsyncWriteExt::write_all(&mut s, b"GET /healthz HTTP/1.0\r\n\r\n").await?;
            let mut buf = String::new();
            tokio::io::AsyncReadExt::read_to_string(&mut s, &mut buf).await?;
            anyhow::ensure!(
                buf.starts_with("HTTP/1.0 200") || buf.starts_with("HTTP/1.1 200"),
                "unhealthy: {}",
                buf.lines().next().unwrap_or("")
            );
        }
        Cmd::Backup { action } => {
            let st = state_from_env().await?;
            match action {
                BackupCmd::Run { target } => {
                    let id = backup::run_backup(&st, "cli", target.as_deref()).await?;
                    let run = backup::runs(&st, 1).await?.remove(0);
                    println!("{}", serde_json::to_string_pretty(&run)?);
                    anyhow::ensure!(
                        run["id"] == id && run["status"] == "success",
                        "backup {}",
                        run["status"]
                    );
                }
                BackupCmd::List => {
                    let s = backup::settings(&st).await?;
                    println!("local archives in {}:", s.local.dir);
                    for (n, size, t) in backup::list_local(std::path::Path::new(&s.local.dir))? {
                        println!("  {n}  {size} bytes  {t}");
                    }
                    if s.pbs.enabled {
                        println!("Proxmox Backup Server snapshots ({}):", s.pbs.repository);
                        for v in backup::pbs_snapshots(&st.cfg, &s.pbs)? {
                            println!(
                                "  {}  {} bytes  encrypted={}",
                                v["snapshot"].as_str().unwrap_or(""),
                                v["size"],
                                v["encrypted"]
                            );
                        }
                    }
                }
                BackupCmd::Verify {
                    file,
                    passphrase_file,
                } => {
                    let pass = match passphrase_file {
                        Some(p) => Some(std::fs::read_to_string(p)?.trim().to_string()),
                        None => backup::local_passphrase(&st.cfg),
                    };
                    let rep = backup::verify_archive(
                        &file,
                        pass.as_deref(),
                        &backup::check_dir(&st.cfg),
                    )?;
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                    anyhow::ensure!(rep.ok, "verification failed");
                }
                BackupCmd::Key { action } => match action {
                    KeyCmd::Create => {
                        println!("{}", backup::key_create(&st.cfg)?);
                        eprintln!(
                            "Store this key (and a paper copy) somewhere safe. It is also kept in {}.",
                            backup::key_path(&st.cfg).display()
                        );
                    }
                    KeyCmd::Show => println!(
                        "{}",
                        serde_json::to_string_pretty(&backup::key_status(&st.cfg)?)?
                    ),
                    KeyCmd::Import { file } => {
                        backup::key_import(&st.cfg, &std::fs::read_to_string(file)?)?;
                        println!("key imported");
                    }
                },
            }
        }
        Cmd::Restore {
            from,
            pbs_snapshot,
            repository,
            fingerprint,
            namespace,
            keyfile,
            passphrase_file,
            to,
            force,
        } => {
            // restore must work on a machine without a database yet: no application state, only the config/env
            let cfg = config::Config::from_env()?;
            if let Some(file) = from {
                let pass = match passphrase_file {
                    Some(p) => Some(std::fs::read_to_string(p)?.trim().to_string()),
                    None => backup::local_passphrase(&cfg),
                };
                let rep = backup::restore_archive(&file, &to, pass.as_deref(), force)?;
                println!(
                    "restored {} documents from {} into {}",
                    rep.documents,
                    rep.created,
                    to.display()
                );
            } else if let Some(snap) = pbs_snapshot {
                let pbs = backup::PbsCfg { enabled: true, repository: repository.ok_or_else(|| anyhow::anyhow!("--repository is required"))?, fingerprint: fingerprint.ok_or_else(|| anyhow::anyhow!("--fingerprint is required (the certificate is never trusted automatically)"))?, namespace: namespace.unwrap_or_default(), ..Default::default() };
                backup::validate_settings(&backup::Settings {
                    pbs: pbs.clone(),
                    ..Default::default()
                })
                .map_err(|e| anyhow::anyhow!(e))?;
                backup::pbs_restore(&cfg, &pbs, &snap, &to, force, keyfile.as_deref())?;
            } else {
                anyhow::bail!("give --from <archive> or --pbs-snapshot <snapshot>");
            }
            println!(
                "Start whitepaper with PAPERLESS_DATA_DIR={0}/data and PAPERLESS_MEDIA_ROOT={0}/media",
                to.display()
            );
        }
        Cmd::Evaluate => println!("{}", evaluate::run(&state_from_env().await?).await?),
        Cmd::Reindex => {
            let st = state_from_env().await?;
            println!(
                "reindexed {} documents",
                search::rebuild_all(&st.pool).await?
            );
        }
        Cmd::Phone { action } => {
            let st = state_from_env().await?;
            match action {
                PhoneCmd::List => {
                    phone::ensure_key(&st.pool, &st.cfg).await?;
                    let key = phone::server_fingerprint(&st.cfg)?;
                    println!("This server's key: {}", phone::code_of(&key));
                    for p in phone::list(&st.pool, None).await? {
                        let state = if p.approved {
                            format!("last used {}", p.last_used)
                        } else {
                            "waits to be approved".into()
                        };
                        println!("{}  {}  {}  {state}", p.id, p.user, p.name);
                    }
                }
                PhoneCmd::Approve { code } => {
                    let (name, user, answer) = phone::approve(&st.pool, &st.cfg, &code).await?;
                    println!("{name:?} may now connect as {user}. Enter this number on the phone:");
                    println!("{} {}", &answer[..3], &answer[3..]);
                }
                PhoneCmd::Remove { id } => {
                    let n =
                        phone::remove(&st.pool, None, (id != "all").then_some(id.as_str())).await?;
                    anyhow::ensure!(n > 0, "no such phone");
                    println!("{n} removed");
                }
            }
        }
        Cmd::User { action } => {
            let st = state_from_env().await?;
            match action {
                UserCmd::Create { username, password } => {
                    auth::create_user(&st.pool, &username, &password, true).await?;
                    println!("created {username}");
                }
                UserCmd::ResetMfa { username } => {
                    let n = crate::sql::query("DELETE FROM mfa_totp WHERE user_id = (SELECT id FROM users WHERE username = ?)").bind(&username).execute(&st.pool).await?.rows_affected();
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
                    // the old password is gone: end every session of that user and what signed in with it
                    for table in ["sessions", "tokens"] {
                        crate::sql::query(format!("DELETE FROM {table} WHERE user_id = (SELECT id FROM users WHERE username = ?)"))
                            .bind(&username)
                            .execute(&st.pool)
                            .await?;
                    }
                    println!("password updated");
                }
            }
        }
        Cmd::Export { dir } => {
            let st = state_from_env().await?;
            migrate::command(&st, &dir).await?;
        }
        Cmd::Import {
            dir,
            passphrase_file,
            force,
        } => {
            let st = state_from_env().await?;
            let report = if unzip::is_zip(&dir) {
                import::import_zip(&st, &dir, force).await?
            } else if dir.is_file() {
                let pass = match passphrase_file {
                    Some(p) => Some(std::fs::read_to_string(p)?.trim().to_string()),
                    None => backup::local_passphrase(&st.cfg),
                };
                import::import_phone_backup(&st, &dir, pass.as_deref(), force).await?
            } else {
                import::import_dir(&st, &dir, force).await?
            };
            println!("{report}");
        }
    }
    Ok(())
}

/// A misspelt or missing OCR language is a configuration error worth failing fast on; a missing
/// Tesseract only disables text extraction (documents are still stored).
fn check_ocr(cfg: &config::Config) -> Result<()> {
    if cfg.ocr_mode() == config::OcrMode::Off {
        return Ok(());
    }
    let have = match ocr::installed_languages() {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("OCR disabled: {e:#}");
            return Ok(());
        }
    };
    let wanted = cfg.ocr_language();
    let Some(l) = wanted.split('+').find(|l| !have.iter().any(|h| h == l)) else {
        tracing::info!("OCR: Tesseract, languages {wanted}");
        return Ok(());
    };
    let have = have.join(", ");
    // chosen in the web UI, and that is where it can be put right: so start
    if cfg.environment()["language"] != wanted.as_str() {
        tracing::warn!(
            "OCR: the language {l:?} set in the web UI is not installed; installed: {have}"
        );
        return Ok(());
    }
    anyhow::bail!(
        "PAPERLESS_OCR_LANGUAGE={wanted:?}: language {l:?} is not installed; installed: {have}"
    )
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
}

/// What runs when the server is told to stop may end, but not for long: Docker kills after 10 seconds, and one upload that
/// got stuck would otherwise keep the server from ever ending. Tasks that were cut off begin anew at the next start.
async fn leave_in_time() {
    shutdown_signal().await;
    tracing::info!("shutting down");
    // a thread: tasks end with the runtime, which itself waits for the page being read
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(8));
        tracing::warn!("not everything ended in time, stopping anyway");
        std::process::exit(0);
    });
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
