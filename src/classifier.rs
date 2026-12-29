//! Pure-Rust "auto" matching classifier: TF-IDF features + multinomial naive Bayes.
//! No external ML runtime. The trained model is persisted in SQLite and retrained in the background.
use crate::sender::{self, Names, Sender};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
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
    dtype: Option<Nb>,
    spath: Option<Nb>,
    tags: Vec<(i64, Nb)>,
    /// Missing in what older versions stored, which is used until it is trained again.
    #[serde(default)]
    senders: Vec<Sender>,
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
const LEARNED: &str = "d.deleted_at IS NULL AND d.id NOT IN (SELECT document_id FROM document_tags WHERE tag_id IN (SELECT id FROM tags WHERE is_inbox_tag = 1))";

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
    /// Its correspondent, whether that is found by itself or not.
    from: Option<i64>,
    /// The correspondents whose names are in the text.
    named: Vec<i64>,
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

async fn count_auto(pool: &crate::sql::Pool) -> Result<i64> {
    crate::sql::scalar(format!("SELECT (SELECT count(*) FROM tags WHERE matching_algorithm = 6) + (SELECT count(*) FROM correspondents WHERE {AUTO_CORRESPONDENT}) + (SELECT count(*) FROM document_types WHERE matching_algorithm = 6) + (SELECT count(*) FROM storage_paths WHERE matching_algorithm = 6)"))
        .fetch_one(pool)
        .await
}

pub async fn fingerprint(pool: &crate::sql::Pool) -> Result<String> {
    let r = crate::sql::query(format!(
        "SELECT count(*) AS n, coalesce(max(d.modified),'') AS m FROM documents d WHERE {LEARNED}"
    ))
    .fetch_one(pool)
    .await?;
    let auto = count_auto(pool).await?;
    // names are learned about, too
    let names = serde_json::to_vec(&auto_correspondents(pool).await?)?;
    Ok(format!(
        "{}:{}:{}:{}",
        r.get::<i64, _>("n"),
        r.get::<String, _>("m"),
        auto,
        crate::enc::hex(Sha256::digest(names))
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
    let auto_exists = count_auto(pool).await?;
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
        .bind(crate::sql::now()).bind(blob).execute(pool).await?;
    *slot().write().unwrap() = Some(Arc::new(model));
    Ok(true)
}

/// Correspondents that are found by themselves: those set to "Auto", and those nobody gave a rule. "None" is a decision.
pub const AUTO_CORRESPONDENT: &str =
    "(matching_algorithm = 6 OR matching_algorithm BETWEEN 1 AND 5 AND trim(\"match\") = '')";

pub async fn auto_correspondents(pool: &crate::sql::Pool) -> Result<Vec<(i64, String)>> {
    crate::sql::query_as(format!(
        "SELECT id, name FROM correspondents WHERE {AUTO_CORRESPONDENT} ORDER BY id"
    ))
    .fetch_all(pool)
    .await
}

/// What the letters of each correspondent have in common. Those without one say nothing: nobody may have got to them yet.
fn learn_senders(names: &[(i64, String)], words: &Words, samples: &[Sample]) -> Vec<Sender> {
    let mut spelled = vec![""; words.documents.len()];
    for (w, n) in &words.numbers {
        spelled[*n as usize] = w;
    }
    let mut by: HashMap<i64, Vec<&Sample>> = HashMap::new();
    let mut named: HashMap<i64, (u32, u32)> = HashMap::new();
    let mut all = vec![0u32; words.documents.len()];
    let mut filed = 0;
    for (s, from) in samples.iter().filter_map(|s| Some((s, s.from?))) {
        filed += 1;
        by.entry(from).or_default().push(s);
        for (w, _) in &s.counts {
            all[*w as usize] += 1;
        }
        for id in &s.named {
            let n = named.entry(*id).or_default();
            n.0 += 1;
            n.1 += u32::from(*id == from);
        }
    }
    names
        .iter()
        .map(|(id, _)| {
            let own = by.get(id).map_or(&[][..], |l| l);
            let mut with: HashMap<u32, u32> = HashMap::new();
            for (w, _) in own.iter().flat_map(|s| &s.counts) {
                *with.entry(*w).or_default() += 1;
            }
            let n = own.len() as u32;
            let (named, right) = named.get(id).copied().unwrap_or_default();
            let with = with
                .iter()
                .map(|(w, k)| (spelled[*w as usize], *k, all[*w as usize] - k));
            Sender {
                named,
                right,
                ..sender::learn(*id, n, filed - n, with)
            }
        })
        .collect()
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
    let (at, as_, atag) = (
        auto_ids("document_types").await?,
        auto_ids("storage_paths").await?,
        auto_ids("tags").await?,
    );
    let names = auto_correspondents(pool).await?;
    let look = Arc::new(Names::new(names.iter().map(|(id, n)| (*id, n.as_str()))));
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
        let (at, as_, look) = (at.clone(), as_.clone(), look.clone());
        (words, samples) = tokio::task::spawn_blocking(move || {
            let lab = |v: Option<i64>, auto: &[i64]| v.filter(|x| auto.contains(x)).unwrap_or(-1);
            for r in rows {
                let from: Option<i64> = r.get("correspondent_id");
                samples.push(Sample {
                    counts: words.count(r.get("content")),
                    // only those that say who they are from teach anything about names
                    named: from.map_or(vec![], |_| look.found(r.get("content"))),
                    from,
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
        let senders = learn_senders(&names, &words, &samples);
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
            senders,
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

/// Who the document is from. The correspondents are asked for each time: one that was made a moment ago is found by its
/// name, and one that is gone is not found any more.
pub async fn sender_of(pool: &crate::sql::Pool, text: &str) -> Result<Option<i64>> {
    let names = auto_correspondents(pool).await?;
    if names.is_empty() {
        return Ok(None);
    }
    let m = slot().read().unwrap().clone();
    let text = text.to_string();
    Ok(tokio::task::spawn_blocking(move || {
        sender_with(m.as_ref().map_or(&[], |m| &m.senders), &names, &text)
    })
    .await?)
}

fn sender_with(known: &[Sender], names: &[(i64, String)], text: &str) -> Option<i64> {
    let end = text.char_indices().nth(READ).map_or(text.len(), |(i, _)| i);
    let text = &text[..end];
    let known: Vec<&Sender> = known
        .iter()
        .filter(|s| names.iter().any(|(id, _)| *id == s.id))
        .collect();
    let named = Names::new(names.iter().map(|(id, n)| (*id, n.as_str()))).found(text);
    sender::guess(&known, &named, &tokenize(text).collect())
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
        run("UPDATE correspondents SET match = 'garden' WHERE id = 3").await;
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
        assert_eq!(p.tags, [1]);
        let p = predict_with(&m, "Your account: balance and interest");
        assert!(p.tags.is_empty());
        assert!(
            m.vocab.len() < 50,
            "words of a single document teach nothing"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Letters as they come: the same words everywhere, some for the subject, and few that only one sender has.
    #[tokio::test]
    async fn finds_who_sent_a_letter() {
        let dir = std::env::temp_dir().join(format!("wp-sender-{}", uuid::Uuid::new_v4()));
        let pool = crate::db::connect(&dir.join("w.db")).await.unwrap();
        let mut seed = 7u64;
        let mut dice = move |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let mut letter = |who: usize| {
            let mut t = String::new();
            if !who.is_multiple_of(3) {
                t += &format!("Firma{who}x Handel GmbH\n");
            }
            t += &format!("Gasse{who} 1{who}00 Ort{} Tel 0800{who}77\n", who % 4);
            t += "Max Muster Hauptstrasse 5 1010 Wien\n";
            for _ in 0..120 {
                let w = dice(300) * dice(300) / 300;
                t += &format!("wort{w} ");
            }
            for _ in 0..25 {
                t += &format!("thema{}w{} ", who % 5, dice(40));
            }
            t += &format!("\nBetrag {} Nummer {}\n", dice(90000), dice(9000000));
            t += &format!(
                "office@firma{who}y.example UID ATU{who}5550{who}\nBank Eins IBAN AT{who}7 88{who}1"
            );
            t
        };
        let sizes = [0, 0, 1, 1, 2, 2, 3, 3, 4, 5, 6, 8, 10, 15, 20, 30, 40, 60];
        for (i, n) in sizes.iter().enumerate() {
            // every third one goes by a name that is in none of its letters
            let name = if i.is_multiple_of(3) {
                format!("Kurz{i}")
            } else {
                format!("Firma{i}x Handel")
            };
            crate::sql::query(
                "INSERT INTO correspondents (id, name, matching_algorithm) VALUES (?, ?, 6)",
            )
            .bind(i as i64 + 1)
            .bind(name)
            .execute(&pool)
            .await
            .unwrap();
            for k in 0..n + 6 {
                // some nobody has filed
                let from = (k < *n).then_some(i as i64 + 1);
                crate::sql::query("INSERT INTO documents (content, correspondent_id, mime_type, checksum, created, modified, added) VALUES (?, ?, 'text/plain', ?, '2025-01-01', '2025-01-01', '2025-01-01')")
                    .bind(letter(i)).bind(from).bind(format!("{i}-{k}")).execute(&pool).await.unwrap();
            }
        }
        let m = train(&pool, String::new()).await.unwrap();
        let names = auto_correspondents(&pool).await.unwrap();
        let mut found = |who: usize| {
            let l = (0..20).map(|_| sender_with(&m.senders, &names, &letter(who)));
            l.collect::<Vec<_>>()
        };
        for (i, n) in sizes.iter().enumerate() {
            let id = i as i64 + 1;
            let found = found(i);
            if !i.is_multiple_of(3) || *n >= 2 {
                assert_eq!(found, [Some(id); 20], "{i}, known from {n} letters");
            } else {
                assert!(!found.contains(&Some(id)), "nothing says who that is");
            }
        }
        // the letters of strangers are about the same subjects, and are left alone
        let taken = (30..50).flat_map(&mut found).flatten().count();
        assert!(taken <= 40, "{taken} of 400 letters of strangers");

        // the names go for new ones at once, and none is given that is gone or has a rule of its own
        let run = async |sql: &str| {
            crate::sql::query(sql).execute(&pool).await.unwrap();
        };
        let before = fingerprint(&pool).await.unwrap();
        run("INSERT INTO correspondents (id, name) VALUES (90, 'Neu & Söhne OG')").await;
        run("INSERT INTO correspondents (id, name, matching_algorithm) VALUES (91, 'Niemand Verlag', 0)").await;
        run("INSERT INTO correspondents (id, name, match) VALUES (92, 'Regel Versand', 'Kundennummer')").await;
        assert_ne!(fingerprint(&pool).await.unwrap(), before);
        let names = auto_correspondents(&pool).await.unwrap();
        let who = |t: &str| sender_with(&m.senders, &names, t);
        assert_eq!(who("NEU & SÖHNE\nIhre Bestellung"), Some(90));
        assert_eq!(who("Niemand Verlag"), None);
        assert_eq!(who("Regel Versand"), None);
        assert_eq!(sender_with(&m.senders, &[], &letter(17)), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
