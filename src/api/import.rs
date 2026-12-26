//! Administrator API that imports a paperless-ngx export: upload the ZIP file in parts, look at what it contains,
//! import it. One import at a time; a restart of the server discards an unfinished one.
use crate::api::extract::Json;
use crate::{
    auth::AuthUser,
    config::Config,
    error::{ApiError, ApiResult},
    import::{self, Checked, Progress, Report, Summary},
    state::AppState,
    unzip,
};
use anyhow::Context;
use axum::{
    body::{Body, HttpBody},
    extract::{Query, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

#[derive(Serialize, Clone, Copy, PartialEq, Default, Debug)]
#[serde(rename_all = "lowercase")]
enum Phase {
    #[default]
    Empty,
    Uploading,
    Checking,
    /// Waits for the administrator to start the import.
    Ready,
    Importing,
    Done,
    Failed,
}

#[derive(Serialize, Clone, Default)]
struct Job {
    state: Phase,
    name: String,
    size: u64,
    received: u64,
    /// What is being done, and how much of it.
    step: &'static str,
    done: u64,
    total: u64,
    summary: Option<Summary>,
    report: Option<Report>,
    error: Option<String>,
    #[serde(skip)]
    checked: Option<Arc<Checked>>,
}

#[derive(Default)]
pub struct Slot {
    job: Mutex<Job>,
    /// Held while a part is written, so that two of them cannot mix.
    writing: tokio::sync::Mutex<()>,
}

impl Slot {
    fn with<R>(&self, f: impl FnOnce(&mut Job) -> R) -> R {
        f(&mut self.job.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

fn admin(u: &AuthUser) -> ApiResult<()> {
    if u.is_superuser {
        Ok(())
    } else {
        Err(ApiError::forbidden())
    }
}
fn conflict(msg: &str) -> ApiError {
    ApiError::Detail(StatusCode::CONFLICT, msg.into())
}

fn zip_path(cfg: &Config) -> PathBuf {
    cfg.data_dir.join("tmp").join("import.zip")
}
/// In the media directory, so that importing needs no second copy of the files.
fn unpacked(cfg: &Config) -> PathBuf {
    cfg.media_root.join("import-upload")
}

/// Removes the files of an upload.
pub fn clean_up(cfg: &Config) {
    let _ = std::fs::remove_file(zip_path(cfg));
    let _ = std::fs::remove_dir_all(unpacked(cfg));
}

fn progress(st: &AppState) -> Progress {
    let slot = st.import.clone();
    Arc::new(move |step, done, total| {
        slot.with(|j| (j.step, j.done, j.total) = (step, done, total));
    })
}

pub async fn get(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    admin(&u)?;
    Ok(Json(serde_json::to_value(st.import.with(|j| j.clone()))?))
}

pub async fn discard(State(st): State<AppState>, u: AuthUser) -> ApiResult<StatusCode> {
    admin(&u)?;
    let _writing = st.import.writing.lock().await;
    st.import.with(|j| {
        if matches!(j.state, Phase::Checking | Phase::Importing) {
            return Err(conflict("The import is running."));
        }
        *j = Job::default();
        Ok(())
    })?;
    clean_up(&st.cfg);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Part {
    name: String,
    size: u64,
    offset: u64,
}

/// One part of the file as the request body. Offset 0 starts a new upload. After a failure `GET /api/import/` tells in
/// `received` where to go on; the last part starts the check.
pub async fn upload(
    State(st): State<AppState>,
    u: AuthUser,
    Query(p): Query<Part>,
    body: Body,
) -> ApiResult<Json<Value>> {
    admin(&u)?;
    let _writing = st.import.writing.lock().await;
    let path = zip_path(&st.cfg);
    st.import.with(|j| {
        if matches!(j.state, Phase::Checking | Phase::Importing) {
            return Err(conflict("An import is running."));
        }
        if p.offset == 0 {
            *j = Job {
                state: Phase::Uploading,
                name: p.name.clone(),
                size: p.size,
                ..Default::default()
            };
        } else if j.state != Phase::Uploading
            || (&j.name, j.size, j.received) != (&p.name, p.size, p.offset)
        {
            return Err(conflict("This part does not continue the upload."));
        }
        Ok(())
    })?;
    if p.offset == 0 {
        clean_up(&st.cfg);
    }
    let received = write_part(&path, &p, body)
        .await
        .map_err(|e| ApiError::bad(format!("The upload failed: {e:#}")))?;
    let complete = received == p.size;
    let job = st.import.with(|j| {
        j.received = received;
        if complete {
            j.state = Phase::Checking;
        }
        j.clone()
    });
    if complete {
        tokio::spawn(check(st.clone()));
    }
    Ok(Json(serde_json::to_value(job)?))
}

async fn write_part(path: &std::path::Path, p: &Part, mut body: Body) -> anyhow::Result<u64> {
    if let Some(d) = path.parent() {
        tokio::fs::create_dir_all(d).await?;
    }
    let mut f = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)
        .await?;
    // what an interrupted part left behind goes
    f.set_len(p.offset).await?;
    f.seek(std::io::SeekFrom::Start(p.offset)).await?;
    let mut at = p.offset;
    while let Some(frame) =
        std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx)).await
    {
        if let Ok(data) = frame.context("the connection was lost")?.into_data() {
            at += data.len() as u64;
            anyhow::ensure!(at <= p.size, "more data than announced");
            f.write_all(&data).await?;
        }
    }
    f.flush().await?;
    Ok(at)
}

async fn check(st: AppState) {
    let progress = progress(&st);
    let cfg = st.cfg.clone();
    let res = tokio::task::spawn_blocking(move || {
        let (zip, dir) = (zip_path(&cfg), unpacked(&cfg));
        std::fs::create_dir_all(&dir)?;
        unzip::extract(&zip, &dir, &|n, total| progress("unpack", n, total))?;
        // from here on the unpacked files are enough; an export can be large
        std::fs::remove_file(&zip)?;
        import::check(&dir, &progress)
    })
    .await
    .map_err(anyhow::Error::from)
    .and_then(|r| r);
    let res = match res {
        Ok(c) => import::summary(&st, &c).await.map(|s| (c, s)),
        Err(e) => Err(e),
    };
    if let Err(e) = &res {
        tracing::warn!("the uploaded export cannot be imported: {e:#}");
        clean_up(&st.cfg);
    }
    st.import.with(|j| match res {
        Ok((c, s)) => {
            j.state = Phase::Ready;
            j.checked = Some(Arc::new(c));
            j.summary = Some(s);
        }
        Err(e) => {
            j.state = Phase::Failed;
            j.error = Some(format!("{e:#}"));
        }
    });
}

#[derive(Deserialize, Default)]
pub struct Options {
    /// Import although files are missing or damaged.
    #[serde(default)]
    force: bool,
}

pub async fn run(
    State(st): State<AppState>,
    u: AuthUser,
    body: Option<Json<Options>>,
) -> ApiResult<StatusCode> {
    admin(&u)?;
    let force = body.is_some_and(|b| b.0.force);
    let checked = st.import.with(|j| {
        let Some(c) = j.checked.clone().filter(|_| j.state == Phase::Ready) else {
            return Err(conflict("There is nothing to import."));
        };
        if !c.problems.is_empty() && !force {
            return Err(ApiError::bad(
                "Some files are missing or damaged; import anyway with \"force\".",
            ));
        }
        (j.state, j.error) = (Phase::Importing, None);
        (j.step, j.done, j.total) = ("import", 0, 0);
        Ok(c)
    })?;
    tokio::spawn(async move {
        // a task of its own, so that even a panic ends the import instead of leaving it "running" forever
        let res = tokio::spawn({
            let st = st.clone();
            async move { import::run(&st, &checked, true, force, &progress(&st)).await }
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|r| r);
        match &res {
            Ok(r) => {
                tracing::info!("{r}");
                clean_up(&st.cfg);
            }
            Err(e) => tracing::error!("import failed: {e:#}"),
        }
        st.import.with(|j| match res {
            Ok(r) => {
                j.state = Phase::Done;
                j.checked = None;
                j.report = Some(r);
            }
            // the files are still there, so it can be tried again
            Err(e) => {
                j.state = Phase::Ready;
                j.error = Some(format!("{e:#}"));
            }
        });
    });
    Ok(StatusCode::ACCEPTED)
}
