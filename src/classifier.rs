//! Pure-Rust "auto" matching classifier: TF-IDF features + multinomial naive Bayes.
//! No external ML runtime. The trained model is persisted in SQLite and retrained in the background.
use anyhow::Result;
use serde::{Deserialize, Serialize};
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

/// Characters of a document that are looked at.
const READ: usize = 30_000;
/// Documents read from the database at once.
const BATCH: i64 = 200;
/// What is learned from: documents somebody has gone through. Those still in the inbox have the labels this very
/// classifier gave them; it would only learn its own mistakes.
const LEARNED: &str = "d.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM document_tags x JOIN tags t ON t.id = x.tag_id WHERE x.document_id = d.id AND t.is_inbox_tag = 1)";

fn tokenize(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| {
            let n = w.chars().count();
            (3..=25).contains(&n)
        })
        .map(|w| w.to_lowercase())
}

/// A document to learn from.
struct Sample {
    /// Words by their number in `Words`, and how often they occur.
    counts: Vec<(u32, f32)>,
    corr: i64,
    dtype: i64,
    spath: i64,
    tags: Vec<i64>,
}

/// Every word of all documents once: a document then takes 8 bytes for each of its words, not the word itself.
#[derive(Default)]
struct Words {
    numbers: HashMap<String, u32>,
    /// In how many documents each occurs.
    documents: Vec<u32>,
}

impl Words {
    fn count(&mut self, text: &str) -> Vec<(u32, f32)> {
        let mut counts: HashMap<u32, f32> = HashMap::new();
        for w in tokenize(text) {
            let next = self.documents.len() as u32;
            let n = *self.numbers.entry(w).or_insert(next);
            if n == next {
                self.documents.push(0);
            }
            *counts.entry(n).or_default() += 1.0;
        }
        for n in counts.keys() {
            self.documents[*n as usize] += 1;
        }
        counts.into_iter().collect()
    }
}

/// `labels` has the class of each document in `feats`.
fn train_nb(feats: &[Vec<(u32, f32)>], labels: &[i64], vocab: usize) -> Option<Nb> {
    let mut classes = labels.to_vec();
    classes.sort_unstable();
    classes.dedup();
    if classes.len() < 2 {
        return None;
    }
    let mut sums = vec![vec![1.0f32; vocab]; classes.len()]; // Laplace smoothing
    let mut counts = vec![0f32; classes.len()];
    for (feat, label) in feats.iter().zip(labels) {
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
    let end = text.char_indices().nth(READ).map_or(text.len(), |(i, _)| i);
    for w in tokenize(&text[..end]) {
        if let Some(i) = m.vocab.get(&w) {
            *tf.entry(*i).or_default() += 1.0;
        }
    }
    tf.into_iter()
        .map(|(i, c)| (i, (1.0 + c.ln()) * m.idf[i as usize]))
        .collect()
}

pub async fn fingerprint(pool: &crate::sql::Pool) -> Result<String> {
    let r = crate::sql::query(format!(
        "SELECT count(*) AS n, coalesce(max(d.modified),'') AS m FROM documents d WHERE {LEARNED}"
    ))
    .fetch_one(pool)
    .await?;
    let auto: i64 = crate::sql::scalar("SELECT (SELECT count(*) FROM tags WHERE matching_algorithm = 6) + (SELECT count(*) FROM correspondents WHERE matching_algorithm = 6) + (SELECT count(*) FROM document_types WHERE matching_algorithm = 6) + (SELECT count(*) FROM storage_paths WHERE matching_algorithm = 6)").fetch_one(pool).await?;
    Ok(format!(
        "{}:{}:{}",
        r.get::<i64, _>("n"),
        r.get::<String, _>("m"),
        auto
    ))
}

pub async fn load(pool: &crate::sql::Pool) -> Result<()> {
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
pub async fn maybe_train(pool: &crate::sql::Pool) -> Result<bool> {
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
    let model = train(pool, fp).await?;
    let blob = serde_json::to_vec(&model)?;
    crate::sql::query("INSERT INTO classifier_model (id, trained, model) VALUES (1, ?, ?) ON CONFLICT(id) DO UPDATE SET trained = excluded.trained, model = excluded.model")
        .bind(chrono::Utc::now().to_rfc3339()).bind(blob).execute(pool).await?;
    *slot().write().unwrap() = Some(Arc::new(model));
    Ok(true)
}

async fn train(pool: &crate::sql::Pool, fp: String) -> Result<Model> {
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
    let (mut words, mut samples) = (Words::default(), vec![]);
    let mut last = 0i64;
    loop {
        let rows = crate::sql::query(format!("SELECT d.id, substr(d.content, 1, {READ}) AS content, d.correspondent_id, d.document_type_id, d.storage_path_id FROM documents d WHERE d.id > ? AND {LEARNED} ORDER BY d.id LIMIT {BATCH}"))
            .bind(last)
            .fetch_all(pool)
            .await?;
        let Some(end) = rows.last().map(|r| r.get::<i64, _>("id")) else {
            break;
        };
        let mut tags: HashMap<i64, Vec<i64>> = HashMap::new();
        for (d, t) in crate::sql::query_as::<(i64, i64)>(
            "SELECT document_id, tag_id FROM document_tags WHERE document_id > ? AND document_id <= ?",
        )
        .bind(last)
        .bind(end)
        .fetch_all(pool)
        .await?
        {
            tags.entry(d).or_default().push(t);
        }
        last = end;
        let (ac, at, as_) = (ac.clone(), at.clone(), as_.clone());
        (words, samples) = tokio::task::spawn_blocking(move || {
            let lab = |v: Option<i64>, auto: &[i64]| v.filter(|x| auto.contains(x)).unwrap_or(-1);
            for r in rows {
                samples.push(Sample {
                    counts: words.count(r.get("content")),
                    corr: lab(r.get("correspondent_id"), &ac),
                    dtype: lab(r.get("document_type_id"), &at),
                    spath: lab(r.get("storage_path_id"), &as_),
                    tags: tags.remove(&r.get("id")).unwrap_or_default(),
                });
            }
            (words, samples)
        })
        .await?;
    }
    let model = tokio::task::spawn_blocking(move || {
        let mut samples: Vec<Sample> = samples;
        let n = samples.len() as f32;
        let mut terms: Vec<(String, u32, u32)> = words
            .numbers
            .into_iter()
            .map(|(w, i)| (w, i, words.documents[i as usize]))
            .filter(|(_, _, d)| *d >= 2 && (*d as f32) <= 0.9 * n.max(2.0))
            .collect();
        terms.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        terms.truncate(4000);
        let mut m = Model {
            fingerprint: fp,
            ..Default::default()
        };
        // from the number of a word to its place in the model
        let mut place = vec![None; words.documents.len()];
        for (i, (w, number, d)) in terms.into_iter().enumerate() {
            m.vocab.insert(w, i as u32);
            m.idf.push(((n + 1.0) / (d as f32 + 1.0)).ln() + 1.0);
            place[number as usize] = Some(i as u32);
        }
        let feats: Vec<Vec<(u32, f32)>> = samples
            .iter_mut()
            .map(|s| {
                std::mem::take(&mut s.counts)
                    .into_iter()
                    .filter_map(|(w, c)| {
                        let i = place[w as usize]?;
                        Some((i, (1.0 + c.ln()) * m.idf[i as usize]))
                    })
                    .collect()
            })
            .collect();
        let v = m.vocab.len();
        let build = |sel: &dyn Fn(&Sample) -> i64| -> Option<Nb> {
            let labels: Vec<i64> = samples.iter().map(sel).collect();
            train_nb(&feats, &labels, v)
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
    Ok(model)
}

#[derive(Default, Debug)]
pub struct Prediction {
    pub correspondent: Option<i64>,
    pub document_type: Option<i64>,
    pub storage_path: Option<i64>,
    pub tags: Vec<i64>,
}

pub fn predict(text: &str) -> Prediction {
    match slot().read().unwrap().clone() {
        Some(m) => predict_with(&m, text),
        None => Prediction::default(),
    }
}

fn predict_with(m: &Model, text: &str) -> Prediction {
    let feat = featurize(m, text);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn learns_from_what_was_checked_and_not_from_the_inbox() {
        let dir = std::env::temp_dir().join(format!("wp-learn-{}", uuid::Uuid::new_v4()));
        let pool = crate::db::connect(&dir.join("w.db")).await.unwrap();
        let run = async |sql: &str| {
            crate::sql::query(sql).execute(&pool).await.unwrap();
        };
        run("INSERT INTO correspondents (id, name, matching_algorithm) VALUES (1, 'Power', 6), (2, 'Bank', 6), (3, 'By hand', 1)").await;
        run("INSERT INTO tags (id, name, matching_algorithm, is_inbox_tag) VALUES (1, 'Invoice', 6, 0), (2, 'Inbox', 1, 1)").await;
        // more than are read at once
        let add = async |id: i64, content: &str, company: i64| {
            crate::sql::query("INSERT INTO documents (id, content, correspondent_id, mime_type, checksum, created, modified, added) VALUES (?, ?, ?, 'text/plain', ?, '2025-01-01', '2025-01-01', '2025-01-01')")
                .bind(id).bind(content).bind(company).bind(id.to_string()).execute(&pool).await.unwrap();
        };
        for i in 0..150 {
            add(3 * i + 1, &format!("kilowatt meter reading number{i}a"), 1).await;
            add(
                3 * i + 2,
                &format!("account balance interest number{i}b"),
                2,
            )
            .await;
            add(3 * i + 3, &format!("garden flowers number{i}c"), 3).await;
        }
        run("INSERT INTO document_tags (document_id, tag_id) SELECT id, 1 FROM documents WHERE correspondent_id = 1").await;
        let before = fingerprint(&pool).await.unwrap();
        // guessed wrong, and nobody has looked at them yet
        for i in 1000..1400 {
            add(i, "kilowatt meter reading", 2).await;
        }
        run("INSERT INTO document_tags (document_id, tag_id) SELECT id, 2 FROM documents WHERE id >= 1000").await;
        assert_eq!(
            fingerprint(&pool).await.unwrap(),
            before,
            "nothing new to learn"
        );

        let m = train(&pool, before).await.unwrap();
        let p = predict_with(&m, "The meter shows many a kilowatt");
        assert_eq!((p.correspondent, p.tags), (Some(1), vec![1]));
        let p = predict_with(&m, "Your account: balance and interest");
        assert_eq!((p.correspondent, p.tags), (Some(2), vec![]));
        // given by a rule: the classifier leaves it alone
        assert_eq!(predict_with(&m, "garden flowers").correspondent, None);
        assert!(
            m.vocab.len() < 50,
            "words of a single document teach nothing"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
