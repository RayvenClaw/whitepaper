//! Pure-Rust "auto" matching classifier: TF-IDF features + multinomial naive Bayes.
//! No external ML runtime. The trained model is persisted in SQLite and retrained in the background.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Serialize, Deserialize, Default, Clone)]
struct Nb {
    classes: Vec<i64>,
    log_prior: Vec<f32>,
    log_like: Vec<Vec<f32>>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Model {
    vocab: HashMap<String, u32>,
    idf: Vec<f32>,
    corr: Option<Nb>,
    dtype: Option<Nb>,
    spath: Option<Nb>,
    tags: Vec<(i64, Nb)>,
    pub fingerprint: String,
}

static MODEL: OnceLock<RwLock<Option<Arc<Model>>>> = OnceLock::new();
fn slot() -> &'static RwLock<Option<Arc<Model>>> {
    MODEL.get_or_init(|| RwLock::new(None))
}

fn tokenize(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| {
            let n = w.chars().count();
            (3..=25).contains(&n)
        })
        .map(|w| w.to_lowercase())
}

struct Sample {
    counts: HashMap<String, f32>,
    corr: i64,
    dtype: i64,
    spath: i64,
    tags: Vec<i64>,
}

fn train_nb(rows: &[(Vec<(u32, f32)>, i64)], vocab: usize) -> Option<Nb> {
    let mut classes: Vec<i64> = rows.iter().map(|r| r.1).collect();
    classes.sort_unstable();
    classes.dedup();
    if classes.len() < 2 {
        return None;
    }
    let mut sums = vec![vec![1.0f32; vocab]; classes.len()]; // Laplace smoothing
    let mut counts = vec![0f32; classes.len()];
    for (feat, label) in rows {
        let ci = classes.binary_search(label).unwrap();
        counts[ci] += 1.0;
        for (i, v) in feat {
            sums[ci][*i as usize] += *v;
        }
    }
    let total: f32 = counts.iter().sum();
    let log_like = sums
        .into_iter()
        .map(|s| {
            let t: f32 = s.iter().sum();
            s.into_iter().map(|x| (x / t).ln()).collect()
        })
        .collect();
    Some(Nb {
        log_prior: counts.iter().map(|c| (c / total).ln()).collect(),
        log_like,
        classes,
    })
}

fn predict_nb(nb: &Nb, feat: &[(u32, f32)]) -> Option<(i64, f32)> {
    let scores: Vec<f32> = nb
        .classes
        .iter()
        .enumerate()
        .map(|(i, _)| {
            nb.log_prior[i]
                + feat
                    .iter()
                    .map(|(j, v)| v * nb.log_like[i][*j as usize])
                    .sum::<f32>()
        })
        .collect();
    let max = scores.iter().cloned().fold(f32::MIN, f32::max);
    let exps: Vec<f32> = scores.iter().map(|s| (s - max).exp()).collect();
    let sum: f32 = exps.iter().sum();
    let (bi, _) = scores
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())?;
    Some((nb.classes[bi], exps[bi] / sum))
}

fn featurize(m: &Model, text: &str) -> Vec<(u32, f32)> {
    let mut tf: HashMap<u32, f32> = HashMap::new();
    for w in tokenize(&text.chars().take(30_000).collect::<String>()) {
        if let Some(i) = m.vocab.get(&w) {
            *tf.entry(*i).or_default() += 1.0;
        }
    }
    tf.into_iter()
        .map(|(i, c)| (i, (1.0 + c.ln()) * m.idf[i as usize]))
        .collect()
}

pub async fn fingerprint(pool: &SqlitePool) -> Result<String> {
    let r = crate::sql::query("SELECT count(*) AS n, coalesce(max(modified),'') AS m FROM documents WHERE deleted_at IS NULL").fetch_one(pool).await?;
    let auto: i64 = crate::sql::scalar("SELECT (SELECT count(*) FROM tags WHERE matching_algorithm = 6) + (SELECT count(*) FROM correspondents WHERE matching_algorithm = 6) + (SELECT count(*) FROM document_types WHERE matching_algorithm = 6) + (SELECT count(*) FROM storage_paths WHERE matching_algorithm = 6)").fetch_one(pool).await?;
    Ok(format!(
        "{}:{}:{}",
        r.get::<i64, _>("n"),
        r.get::<String, _>("m"),
        auto
    ))
}

pub async fn load(pool: &SqlitePool) -> Result<()> {
    if let Some(blob) =
        crate::sql::scalar::<Vec<u8>>("SELECT model FROM classifier_model WHERE id = 1")
            .fetch_optional(pool)
            .await?
        && let Ok(m) = serde_json::from_slice::<Model>(&blob)
    {
        *slot().write().unwrap() = Some(Arc::new(m));
    }
    Ok(())
}

/// Train when AUTO entities exist and the data changed since the last training.
pub async fn maybe_train(pool: &SqlitePool) -> Result<bool> {
    let auto_exists: i64 = crate::sql::scalar("SELECT (SELECT count(*) FROM tags WHERE matching_algorithm = 6) + (SELECT count(*) FROM correspondents WHERE matching_algorithm = 6) + (SELECT count(*) FROM document_types WHERE matching_algorithm = 6) + (SELECT count(*) FROM storage_paths WHERE matching_algorithm = 6)").fetch_one(pool).await?;
    if auto_exists == 0 {
        return Ok(false);
    }
    let fp = fingerprint(pool).await?;
    if slot()
        .read()
        .unwrap()
        .as_ref()
        .is_some_and(|m| m.fingerprint == fp)
    {
        return Ok(false);
    }
    let auto_ids = |table: &'static str| {
        let pool = pool.clone();
        async move {
            crate::sql::scalar::<i64>(&format!(
                "SELECT id FROM {table} WHERE matching_algorithm = 6"
            ))
            .fetch_all(&pool)
            .await
        }
    };
    let (ac, at, as_, atag) = (
        auto_ids("correspondents").await?,
        auto_ids("document_types").await?,
        auto_ids("storage_paths").await?,
        auto_ids("tags").await?,
    );
    let rows = crate::sql::query("SELECT id, content, correspondent_id, document_type_id, storage_path_id FROM documents WHERE deleted_at IS NULL").fetch_all(pool).await?;
    let mut samples = vec![];
    for r in rows {
        let id: i64 = r.get("id");
        let tags: Vec<i64> =
            crate::sql::scalar("SELECT tag_id FROM document_tags WHERE document_id = ?")
                .bind(id)
                .fetch_all(pool)
                .await?;
        let lab = |v: Option<i64>, auto: &Vec<i64>| v.filter(|x| auto.contains(x)).unwrap_or(-1);
        let content: String = r.get("content");
        let mut counts: HashMap<String, f32> = HashMap::new();
        for w in tokenize(&content.chars().take(30_000).collect::<String>()) {
            *counts.entry(w).or_default() += 1.0;
        }
        samples.push(Sample {
            counts,
            corr: lab(r.get("correspondent_id"), &ac),
            dtype: lab(r.get("document_type_id"), &at),
            spath: lab(r.get("storage_path_id"), &as_),
            tags,
        });
    }
    let model = tokio::task::spawn_blocking(move || {
        let n = samples.len() as f32;
        let mut df: HashMap<&str, u32> = HashMap::new();
        for s in &samples {
            for w in s.counts.keys() {
                *df.entry(w.as_str()).or_default() += 1;
            }
        }
        let mut terms: Vec<(&str, u32)> = df
            .into_iter()
            .filter(|(_, d)| *d >= 2 && (*d as f32) <= 0.9 * n.max(2.0))
            .collect();
        terms.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        terms.truncate(4000);
        let mut m = Model {
            fingerprint: fp,
            ..Default::default()
        };
        for (i, (w, d)) in terms.iter().enumerate() {
            m.vocab.insert(w.to_string(), i as u32);
            m.idf.push(((n + 1.0) / (*d as f32 + 1.0)).ln() + 1.0);
        }
        let feats: Vec<Vec<(u32, f32)>> = samples
            .iter()
            .map(|s| {
                s.counts
                    .iter()
                    .filter_map(|(w, c)| {
                        m.vocab
                            .get(w)
                            .map(|i| (*i, (1.0 + c.ln()) * m.idf[*i as usize]))
                    })
                    .collect()
            })
            .collect();
        let v = m.vocab.len();
        let build = |sel: &dyn Fn(&Sample) -> i64| -> Option<Nb> {
            train_nb(
                &feats
                    .iter()
                    .cloned()
                    .zip(samples.iter().map(sel))
                    .collect::<Vec<_>>(),
                v,
            )
        };
        if !ac.is_empty() {
            m.corr = build(&|s| s.corr);
        }
        if !at.is_empty() {
            m.dtype = build(&|s| s.dtype);
        }
        if !as_.is_empty() {
            m.spath = build(&|s| s.spath);
        }
        for t in &atag {
            if let Some(nb) = build(&|s| s.tags.contains(t) as i64) {
                m.tags.push((*t, nb));
            }
        }
        m
    })
    .await?;
    let blob = serde_json::to_vec(&model)?;
    crate::sql::query("INSERT INTO classifier_model (id, trained, model) VALUES (1, ?, ?) ON CONFLICT(id) DO UPDATE SET trained = excluded.trained, model = excluded.model")
        .bind(chrono::Utc::now().to_rfc3339()).bind(blob).execute(pool).await?;
    *slot().write().unwrap() = Some(Arc::new(model));
    Ok(true)
}

#[derive(Default, Debug)]
pub struct Prediction {
    pub correspondent: Option<i64>,
    pub document_type: Option<i64>,
    pub storage_path: Option<i64>,
    pub tags: Vec<i64>,
}

pub fn predict(text: &str) -> Prediction {
    let Some(m) = slot().read().unwrap().clone() else {
        return Prediction::default();
    };
    let feat = featurize(&m, text);
    if feat.is_empty() {
        return Prediction::default();
    }
    let pick = |nb: &Option<Nb>| {
        nb.as_ref()
            .and_then(|nb| predict_nb(nb, &feat))
            .filter(|(c, p)| *c >= 0 && *p > 0.6)
            .map(|(c, _)| c)
    };
    Prediction {
        correspondent: pick(&m.corr),
        document_type: pick(&m.dtype),
        storage_path: pick(&m.spath),
        tags: m
            .tags
            .iter()
            .filter(|(_, nb)| predict_nb(nb, &feat).is_some_and(|(c, p)| c == 1 && p > 0.6))
            .map(|(t, _)| *t)
            .collect(),
    }
}
