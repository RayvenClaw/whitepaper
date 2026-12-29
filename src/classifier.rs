//! What the archive teaches about labels: who a document is from (`sender.rs`), and its tags, type and storage path by its
//! words and its sender (`learn.rs`). The model is kept in SQLite and trained again in the background.
use crate::learn::{self, Features, Kind, Label};
use crate::sender::{self, Names, Sender};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Model {
    /// The words that say something about a label, and senders as `sender 12`.
    vocab: HashMap<String, u32>,
    idf: Vec<f32>,
    types: Kind,
    paths: Kind,
    tags: Vec<Label>,
    pub senders: Vec<Sender>,
    pub fingerprint: String,
}

static MODEL: OnceLock<RwLock<Arc<Model>>> = OnceLock::new();
fn slot() -> &'static RwLock<Arc<Model>> {
    MODEL.get_or_init(Default::default)
}

/// What was learned last.
pub fn model() -> Arc<Model> {
    slot().read().unwrap().clone()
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
    dtype: Option<i64>,
    spath: Option<i64>,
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

/// How much it counts who a document is from, beside all its words together.
const FROM: f32 = 0.5;

fn from_word(sender: i64) -> String {
    // a space is in no word
    format!("sender {sender}")
}

/// How often a word occurs, how rare it is, and in how many different words. So a long document does not count more.
fn weight(count: f32, idf: f32, different: usize) -> f32 {
    (1.0 + count.ln()) * idf / (9.0 * different as f32).sqrt()
}

/// Labels something is learned about: those set to "Auto", and those nobody gave a rule. "None" is a decision, and what is
/// in the inbox is no subject.
const LEARNABLE: &str =
    "(matching_algorithm = 6 OR matching_algorithm BETWEEN 1 AND 5 AND trim(\"match\") = '')";

async fn learnable(pool: &crate::sql::Pool, table: &str) -> Result<Vec<(i64, String)>> {
    let no_inbox = if table == "tags" {
        "AND is_inbox_tag = 0"
    } else {
        ""
    };
    crate::sql::query_as(format!(
        "SELECT id, name FROM {table} WHERE {LEARNABLE} {no_inbox} ORDER BY id"
    ))
    .fetch_all(pool)
    .await
}

struct Labels {
    correspondents: Vec<(i64, String)>,
    types: Vec<i64>,
    paths: Vec<i64>,
    tags: Vec<i64>,
}

async fn labels(pool: &crate::sql::Pool) -> Result<Labels> {
    let ids = async |table| -> Result<Vec<i64>> {
        let l = learnable(pool, table).await?;
        Ok(l.into_iter().map(|(id, _)| id).collect())
    };
    Ok(Labels {
        correspondents: learnable(pool, "correspondents").await?,
        types: ids("document_types").await?,
        paths: ids("storage_paths").await?,
        tags: ids("tags").await?,
    })
}

/// Changes when there is something else to learn: other documents, texts, labels or names. A new title or note is nothing.
async fn fingerprint(pool: &crate::sql::Pool, l: &Labels) -> Result<String> {
    let mut h = Sha256::new();
    // the 3 says how it is learned
    h.update(serde_json::to_vec(&(
        3,
        &l.correspondents,
        &l.types,
        &l.paths,
        &l.tags,
    ))?);
    /// Its id, correspondent, type and storage path, and how long its text is.
    type Filed = (i64, Option<i64>, Option<i64>, Option<i64>, i64);
    let docs: Vec<Filed> = crate::sql::query_as(format!(
        "SELECT d.id, d.correspondent_id, d.document_type_id, d.storage_path_id, octet_length(d.content) FROM documents d WHERE {LEARNED} ORDER BY d.id"
    ))
    .fetch_all(pool)
    .await?;
    for d in &docs {
        for n in [
            d.0,
            d.1.unwrap_or(-1),
            d.2.unwrap_or(-1),
            d.3.unwrap_or(-1),
            d.4,
        ] {
            h.update(n.to_le_bytes());
        }
    }
    let tags: Vec<(i64, i64)> = crate::sql::query_as(
        "SELECT document_id, tag_id FROM document_tags ORDER BY document_id, tag_id",
    )
    .fetch_all(pool)
    .await?;
    for (d, t) in tags {
        if docs.binary_search_by_key(&d, |d| d.0).is_ok() {
            h.update(d.to_le_bytes());
            h.update(t.to_le_bytes());
        }
    }
    Ok(crate::enc::hex(h.finalize()))
}

pub async fn load(pool: &crate::sql::Pool) -> Result<()> {
    if let Some(blob) =
        crate::sql::scalar::<Vec<u8>>("SELECT model FROM classifier_model WHERE id = 1")
            .fetch_optional(pool)
            .await?
        && let Ok(m) = serde_json::from_slice::<Model>(&blob)
    {
        *slot().write().unwrap() = Arc::new(m);
    }
    Ok(())
}

/// Train when there are labels to learn about and something changed since the last time.
pub async fn maybe_train(pool: &crate::sql::Pool) -> Result<bool> {
    let l = labels(pool).await?;
    if l.correspondents.is_empty() && l.types.is_empty() && l.paths.is_empty() && l.tags.is_empty()
    {
        return Ok(false);
    }
    let fp = fingerprint(pool, &l).await?;
    if model().fingerprint == fp {
        return Ok(false);
    }
    let model = train(pool, l, fp, i64::MAX).await?;
    let blob = serde_json::to_vec(&model)?;
    crate::sql::query("INSERT INTO classifier_model (id, trained, model) VALUES (1, ?, ?) ON CONFLICT(id) DO UPDATE SET trained = excluded.trained, model = excluded.model")
        .bind(crate::sql::now()).bind(blob).execute(pool).await?;
    *slot().write().unwrap() = Arc::new(model);
    Ok(true)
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

/// The documents that are learned from, the oldest first.
pub async fn checked(pool: &crate::sql::Pool) -> Result<Vec<i64>> {
    crate::sql::scalar(format!(
        "SELECT d.id FROM documents d WHERE {LEARNED} ORDER BY d.id"
    ))
    .fetch_all(pool)
    .await
}

/// What would be known if a document and those after it were not there yet.
pub async fn learn_before(pool: &crate::sql::Pool, id: i64) -> Result<Model> {
    train(pool, labels(pool).await?, String::new(), id).await
}

/// Learns from the documents before `end`.
async fn train(pool: &crate::sql::Pool, l: Labels, fp: String, end: i64) -> Result<Model> {
    let look = Arc::new(Names::new(
        l.correspondents.iter().map(|(id, n)| (*id, n.as_str())),
    ));
    let (mut words, mut samples) = (Words::default(), vec![]);
    let mut last = 0i64;
    loop {
        let rows = crate::sql::query(format!("SELECT d.id, substr(d.content, 1, {READ}) AS content, d.correspondent_id, d.document_type_id, d.storage_path_id FROM documents d WHERE d.id > ? AND d.id < ? AND {LEARNED} ORDER BY d.id LIMIT {BATCH}"))
            .bind(last)
            .bind(end)
            .fetch_all(pool)
            .await?;
        let Some(to) = rows.last().map(|r| r.get::<i64, _>("id")) else {
            break;
        };
        let mut tags: HashMap<i64, Vec<i64>> = HashMap::new();
        for (d, t) in crate::sql::query_as::<(i64, i64)>(
            "SELECT document_id, tag_id FROM document_tags WHERE document_id > ? AND document_id <= ?",
        )
        .bind(last)
        .bind(to)
        .fetch_all(pool)
        .await?
        {
            tags.entry(d).or_default().push(t);
        }
        last = to;
        let look = look.clone();
        (words, samples) = tokio::task::spawn_blocking(move || {
            for r in rows {
                let from: Option<i64> = r.get("correspondent_id");
                samples.push(Sample {
                    counts: words.count(r.get("content")),
                    // only those that say who they are from teach anything about names
                    named: from.map_or(vec![], |_| look.found(r.get("content"))),
                    from,
                    dtype: r.get("document_type_id"),
                    spath: r.get("storage_path_id"),
                    tags: tags.remove(&r.get("id")).unwrap_or_default(),
                });
            }
            (words, samples)
        })
        .await?;
    }
    Ok(tokio::task::spawn_blocking(move || learn_all(&l, words, samples, fp)).await?)
}

fn learn_all(l: &Labels, words: Words, mut samples: Vec<Sample>, fingerprint: String) -> Model {
    let senders = learn_senders(&l.correspondents, &words, &samples);
    let n = samples.len() as f32;
    // what is in one document only, or in nearly all, says nothing
    let mut idf: Vec<f32> = vec![];
    let place: Vec<Option<u32>> = (words.documents.iter())
        .map(|d| {
            let d = *d as f32;
            (d >= 2.0 && d <= 0.9 * n.max(2.0)).then(|| {
                idf.push(((n + 1.0) / (d + 1.0)).ln() + 1.0);
                idf.len() as u32 - 1
            })
        })
        .collect();
    // the senders come after the words
    let mut from: HashMap<i64, u32> = HashMap::new();
    let docs: Vec<Features> = samples
        .iter_mut()
        .map(|s| {
            let counts = std::mem::take(&mut s.counts);
            let different = counts.len();
            let mut x: Features = counts
                .into_iter()
                .filter_map(|(w, c)| {
                    let w = place[w as usize]?;
                    Some((w, weight(c, idf[w as usize], different)))
                })
                .collect();
            let next = (idf.len() + from.len()) as u32;
            x.extend(s.from.map(|id| (*from.entry(id).or_insert(next), FROM)));
            x.sort_unstable_by_key(|(w, _)| *w);
            x
        })
        .collect();
    let all = idf.len() + from.len();
    // a document without a type may just not have got one yet; tags are many, and what is missing was left out
    let one = |give: &[i64], of: fn(&Sample) -> Option<i64>| {
        Kind::learn(&docs, all, give, |i| of(&samples[i]))
    };
    let mut types = one(&l.types, |s| s.dtype);
    let mut paths = one(&l.paths, |s| s.spath);
    let mut tags: Vec<Label> = (l.tags.iter())
        .filter_map(|id| {
            learn::learn(*id, &docs, all, learn::TAG, |i| {
                Some(samples[i].tags.contains(id))
            })
        })
        .collect();
    // only what is needed is kept, in the same order: it is looked up by that
    let kept: BTreeSet<u32> = (types.words().chain(paths.words()))
        .chain(tags.iter().flat_map(Label::words))
        .collect();
    let kept: Vec<u32> = kept.into_iter().collect();
    types.renumber(&kept);
    paths.renumber(&kept);
    tags.iter_mut().for_each(|l| l.renumber(&kept));
    let words = (words.numbers.into_iter()).filter_map(|(w, n)| Some((w, place[n as usize]?)));
    let vocab = words
        .chain(from.iter().map(|(id, n)| (from_word(*id), *n)))
        .filter_map(|(w, n)| Some((w, kept.binary_search(&n).ok()? as u32)))
        .collect();
    Model {
        vocab,
        idf: (kept.iter())
            .map(|w| idf.get(*w as usize).copied().unwrap_or_default())
            .collect(),
        types,
        paths,
        tags,
        senders,
        fingerprint,
    }
}

/// The labels that fit a document, the best first. Some of them may be gone since.
#[derive(Default, Debug)]
pub struct Fitting {
    pub types: Vec<i64>,
    pub paths: Vec<i64>,
    pub tags: Vec<i64>,
}

/// The part of a text that is looked at.
fn beginning(text: &str) -> &str {
    &text[..text.char_indices().nth(READ).map_or(text.len(), |(i, _)| i)]
}

impl Model {
    /// What fits the text of a document from this sender.
    pub fn fitting(&self, text: &str, sender: Option<i64>) -> Fitting {
        let mut counts: HashMap<String, f32> = HashMap::new();
        for w in tokenize(beginning(text)) {
            *counts.entry(w).or_default() += 1.0;
        }
        let different = counts.len();
        let mut x: Features = counts
            .iter()
            .filter_map(|(w, c)| {
                let i = *self.vocab.get(w)?;
                Some((i, weight(*c, self.idf[i as usize], different)))
            })
            .collect();
        x.extend(sender.and_then(|id| Some((*self.vocab.get(&from_word(id))?, FROM))));
        // without a word that says something there is only how common a label is
        if x.is_empty() {
            return Fitting::default();
        }
        Fitting {
            types: self.types.fits(&x),
            paths: self.paths.fits(&x),
            tags: learn::fitting(&self.tags, &x),
        }
    }

    /// Who the document is from, of those with these names. One that was made a moment ago is found by its name.
    pub fn sender(&self, ids: &[i64], names: &Names, text: &str) -> Option<i64> {
        let text = beginning(text);
        let known: Vec<&Sender> = (self.senders.iter())
            .filter(|s| ids.contains(&s.id))
            .collect();
        sender::guess(&known, &names.found(text), &tokenize(text).collect())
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
        let print = async || {
            let l = labels(&pool).await.unwrap();
            fingerprint(&pool, &l).await.unwrap()
        };
        let before = print().await;
        // guessed wrong, and nobody has looked at them yet
        for i in 1000..1400 {
            add(i, "kilowatt meter reading", 2).await;
        }
        run("INSERT INTO document_tags (document_id, tag_id) SELECT id, 2 FROM documents WHERE id >= 1000").await;
        run("UPDATE documents SET title = 'New', modified = '2025-02-02'").await;
        assert_eq!(print().await, before, "nothing new to learn");
        run("UPDATE documents SET document_type_id = NULL, storage_path_id = NULL, correspondent_id = 3 WHERE id = 1").await;
        assert_ne!(print().await, before);

        let l = labels(&pool).await.unwrap();
        let m = train(&pool, l, String::new(), i64::MAX).await.unwrap();
        let tags = |text: &str, from| m.fitting(text, from).tags;
        assert_eq!(tags("The meter shows many a kilowatt", None), [1]);
        assert!(tags("Your account: balance and interest", None).is_empty());
        assert!(tags("Nothing known", None).is_empty());
        // who it is from says something, too
        assert_eq!(tags("Nothing known", Some(1)), [1]);
        assert!(
            m.vocab.len() < 50,
            "words of a single document teach nothing"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Letters as they come: the same words everywhere, some for the subject, and few that only one sender has.
    #[tokio::test]
    async fn findswho_sent_a_letter() {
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
        let print = async || {
            let l = labels(&pool).await.unwrap();
            fingerprint(&pool, &l).await.unwrap()
        };
        let l = labels(&pool).await.unwrap();
        let m = train(&pool, l, String::new(), i64::MAX).await.unwrap();
        let sender = async || {
            let l = labels(&pool).await.unwrap().correspondents;
            let ids: Vec<i64> = l.iter().map(|(id, _)| *id).collect();
            let names = Names::new(l.iter().map(|(id, n)| (*id, n.as_str())));
            let m = m.clone();
            move |t: &str| m.sender(&ids, &names, t)
        };
        let who = sender().await;
        let mut found = |i: usize| {
            let l = (0..20).map(|_| who(&letter(i)));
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
        let before = print().await;
        run("INSERT INTO correspondents (id, name) VALUES (90, 'Neu & Söhne OG')").await;
        run("INSERT INTO correspondents (id, name, matching_algorithm) VALUES (91, 'Niemand Verlag', 0)").await;
        run("INSERT INTO correspondents (id, name, match) VALUES (92, 'Regel Versand', 'Kundennummer')").await;
        assert_ne!(print().await, before);
        let who = sender().await;
        assert_eq!(who("NEU & SÖHNE\nIhre Bestellung"), Some(90));
        assert_eq!(who("Niemand Verlag"), None);
        assert_eq!(who("Regel Versand"), None);
        run("DELETE FROM correspondents WHERE id = 18").await;
        assert_eq!(sender().await(&letter(17)), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Made-up letters of 40 senders, five types and six subjects. A third has no type yet, and tag 6 was given by the dice.
    #[tokio::test]
    async fn tags_and_types_from_a_small_archive() {
        for (docs, seed0) in [(300usize, 8u64), (300, 9)] {
            let dir = std::env::temp_dir().join(format!("wp-m-{}", uuid::Uuid::new_v4()));
            let pool = crate::db::connect(&dir.join("w.db")).await.unwrap();
            let mut seed = seed0;
            let mut dice = move |n: usize| {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (seed >> 33) as usize % n
            };
            // a letter: who it is from, its type, and the tags it should have
            let mut letter = || {
                let who = dice(40) * dice(40) / 40;
                let subject = who % 6;
                // most senders send mostly one type
                let kind = if dice(4) > 0 { who % 5 } else { dice(5) };
                let mut t = format!("Firma{who}x Gasse{who} 1{who}00\n");
                let words = 60 + dice(200);
                for _ in 0..words {
                    let w = dice(3000) * dice(3000) / 3000;
                    t += &format!("wort{w} ");
                }
                for _ in 0..4 + dice(8) {
                    t += &format!("typ{kind}w{} ", dice(15));
                }
                for _ in 0..2 {
                    t += &format!("typ{}w{} ", dice(5), dice(15));
                }
                for _ in 0..4 + dice(10) {
                    t += &format!("thema{subject}w{} ", dice(25));
                }
                let mut tags = vec![];
                if subject < 4 {
                    tags.push(subject as i64 + 1);
                }
                if kind == 1 && subject > 2 {
                    tags.push(5);
                }
                // a tag given at random cannot be learned
                if dice(12) == 0 {
                    tags.push(6);
                }
                (t, who as i64 + 1, kind as i64 + 1, tags)
            };
            for i in 1..=40 {
                crate::sql::query(
                    "INSERT INTO correspondents (id, name, matching_algorithm) VALUES (?, ?, 6)",
                )
                .bind(i as i64)
                .bind(format!("Firma{}x", i - 1))
                .execute(&pool)
                .await
                .unwrap();
            }
            for i in 1..=6 {
                crate::sql::query(
                    "INSERT INTO tags (id, name, matching_algorithm) VALUES (?, ?, 6)",
                )
                .bind(i as i64)
                .bind(format!("t{i}"))
                .execute(&pool)
                .await
                .unwrap();
                crate::sql::query(
                    "INSERT INTO document_types (id, name, matching_algorithm) VALUES (?, ?, 6)",
                )
                .bind(i as i64)
                .bind(format!("d{i}"))
                .execute(&pool)
                .await
                .unwrap();
            }
            let mut tx = pool.begin().await.unwrap();
            for i in 1..=docs {
                let (t, who, kind, tags) = letter();
                // a part of the archive has no type
                let kind = (i % 3 != 0).then_some(kind);
                crate::sql::query("INSERT INTO documents (id, content, correspondent_id, document_type_id, mime_type, checksum, created, modified, added) VALUES (?, ?, ?, ?, 'text/plain', ?, '2025-01-01', '2025-01-01', '2025-01-01')")
                    .bind(i as i64).bind(t).bind(who).bind(kind).bind(i.to_string()).execute(&mut *tx).await.unwrap();
                for g in tags {
                    crate::sql::query(
                        "INSERT INTO document_tags (document_id, tag_id) VALUES (?, ?)",
                    )
                    .bind(i as i64)
                    .bind(g)
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                }
            }
            tx.commit().await.unwrap();
            let m = train(&pool, labels(&pool).await.unwrap(), String::new(), i64::MAX)
                .await
                .unwrap();
            let (mut ok, mut wrong, mut hit, mut extra, mut miss) = (0, 0, 0, 0, 0);
            for _ in 0..500 {
                let (t, who, kind, tags) = letter();
                let p = m.fitting(&t, Some(who));
                match p.types.first().copied() {
                    Some(k) if k == kind => ok += 1,
                    Some(_) => wrong += 1,
                    None => {}
                }
                for g in 1..=5 {
                    match (p.tags.contains(&g), tags.contains(&g)) {
                        (true, true) => hit += 1,
                        (true, false) => extra += 1,
                        (false, true) => miss += 1,
                        _ => {}
                    }
                }
                extra += usize::from(p.tags.contains(&6));
            }
            assert!(
                ok >= 460 && wrong <= 25,
                "types: {ok} right, {wrong} wrong of 500"
            );
            assert!(
                hit >= 9 * miss && extra <= 20,
                "tags: {hit} right, {extra} wrong, {miss} missed"
            );
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
