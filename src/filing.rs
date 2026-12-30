//! Which labels a document gets by itself: by the rules people wrote, and by what the archive teaches (`classifier.rs`).
use crate::{
    api::util::{IN_IDS, id_list},
    classifier::{self, Model},
    dates,
    matching::{self, Rule},
    sender::{self, Names},
    state::AppState,
};
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

/// Rules take longer to get ready than to be used, and are the same for one document after the other.
fn ready(algorithm: i64, pattern: &str, insensitive: bool) -> Option<Arc<Rule>> {
    type Ready = HashMap<(i64, String, bool), Option<Arc<Rule>>>;
    static READY: Mutex<Option<Ready>> = Mutex::new(None);
    let mut all = READY.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_default();
    // those that were changed since are in there, too
    if all.len() > 2000 {
        all.clear();
    }
    all.entry((algorithm, pattern.to_string(), insensitive))
        .or_insert_with(|| Rule::new(algorithm, pattern, insensitive).map(Arc::new))
        .clone()
}

/// The labels of one kind.
#[derive(Default)]
struct Kind {
    /// By name.
    rules: Vec<(i64, Arc<Rule>)>,
    /// Set to "Auto".
    auto: HashSet<i64>,
    /// Without a rule, and not set to "None".
    open: HashSet<i64>,
}

impl Kind {
    /// Whose rules match the text, by name.
    fn matching(&self, text: &str) -> Vec<i64> {
        self.rules
            .iter()
            .filter(|(_, r)| r.matches(text))
            .map(|(id, _)| *id)
            .collect()
    }
}

/// Everything that is needed to file documents, as it was when it was loaded.
pub struct Filing {
    correspondents: Kind,
    types: Kind,
    paths: Kind,
    tags: Kind,
    senders: Vec<i64>,
    names: Names,
    model: Arc<Model>,
}

#[derive(Default, Debug, PartialEq)]
pub struct Assigned {
    pub correspondent: Option<i64>,
    pub document_type: Option<i64>,
    pub storage_path: Option<i64>,
    pub tags: Vec<i64>,
}

/// What fits a document, also what is not clear enough to be given to it by itself.
struct Fits {
    correspondents: Vec<i64>,
    types: Vec<i64>,
    paths: Vec<i64>,
    tags: Vec<i64>,
    /// If no type is sure, the most likely ones for somebody to choose from, the best first.
    likely_types: Vec<i64>,
}

impl Filing {
    /// With `user` only the labels they know of.
    pub async fn load(st: &AppState, user: Option<&crate::auth::AuthUser>) -> Result<Self> {
        let mut named = vec![];
        let mut kind = async |table: &str, what: &str| -> Result<Kind> {
            let seen = user.map_or("1".into(), |u| u.visible(what, "l"));
            let rows = crate::sql::query(format!("SELECT l.id, l.name, l.\"match\", l.matching_algorithm, l.is_insensitive FROM {table} l WHERE l.matching_algorithm <> 0 AND {seen} ORDER BY l.name"))
                .fetch_all(&st.pool)
                .await?;
            let mut k = Kind::default();
            for r in rows {
                let (id, pattern): (i64, &str) = (r.get("id"), r.get("match"));
                let how: i64 = r.get("matching_algorithm");
                let open = pattern.trim().is_empty();
                if how == matching::AUTO {
                    k.auto.insert(id);
                } else if open {
                    k.open.insert(id);
                } else if let Some(rule) =
                    ready(how, pattern, r.get::<i64, _>("is_insensitive") != 0)
                {
                    k.rules.push((id, rule));
                }
                if table == "correspondents" && (open || how == matching::AUTO) {
                    named.push((id, r.get::<String, _>("name")));
                }
            }
            Ok(k)
        };
        let correspondents = kind("correspondents", "correspondent").await?;
        let types = kind("document_types", "documenttype").await?;
        let paths = kind("storage_paths", "storagepath").await?;
        let tags = kind("tags", "tag").await?;
        Ok(Self {
            correspondents,
            types,
            paths,
            tags,
            senders: named.iter().map(|(id, _)| *id).collect(),
            names: Names::new(named.iter().map(|(id, n)| (*id, n.as_str()))),
            model: classifier::model(),
        })
    }

    /// The same with something else learned.
    pub fn with(mut self, model: Model) -> Self {
        self.model = Arc::new(model);
        self
    }

    /// `from` is its correspondent, if that is known.
    fn fits(&self, text: &str, from: Option<i64>) -> Fits {
        let mut correspondents = self.correspondents.matching(text);
        // a rule was written by somebody and counts for more than a guess
        if correspondents.is_empty() {
            correspondents.extend(self.model.sender(&self.senders, &self.names, text));
        }
        let found = (self.model).fitting(text, from.or(correspondents.first().copied()));
        let may = |kind: &Kind, id: &i64| kind.auto.contains(id) || kind.open.contains(id);
        let with = |kind: &Kind, learned: Vec<i64>| {
            let mut all = kind.matching(text);
            all.extend(learned.iter().filter(|id| may(kind, id)));
            all
        };
        let types = with(&self.types, found.dtype.into_iter().collect());
        let paths = with(&self.paths, found.spath.into_iter().collect());
        let likely_types = match types.is_empty() {
            true => (found.types.into_iter())
                .filter(|id| may(&self.types, id))
                .collect(),
            // a rule was written by somebody, and leaves nothing to guess
            false => types.clone(),
        };
        Fits {
            likely_types,
            tags: with(&self.tags, found.tags),
            types,
            paths,
            correspondents,
        }
    }

    /// What a document with this text gets by itself; of several that fit the first, as with paperless-ngx. Tags and storage
    /// paths that nobody asked for are only suggested: a document has many tags, and a path moves its file.
    pub fn assign(&self, text: &str, from: Option<i64>) -> Assigned {
        let text = beginning(text);
        let fits = self.fits(text, from);
        let asked = |k: &Kind, id: &i64| !k.open.contains(id);
        let mut tags = fits.tags;
        tags.retain(|id| asked(&self.tags, id));
        Assigned {
            correspondent: fits.correspondents.first().copied(),
            document_type: fits.types.first().copied(),
            storage_path: fits.paths.into_iter().find(|id| asked(&self.paths, id)),
            tags,
        }
    }
}

/// Of long documents the rules see the beginning.
fn beginning(text: &str) -> &str {
    &text[..text
        .char_indices()
        .nth(200_000)
        .map_or(text.len(), |(i, _)| i)]
}

/// The labels of a new document.
pub async fn assign(st: &AppState, text: &str, from: Option<i64>) -> Result<Assigned> {
    let filing = Filing::load(st, None).await?;
    let text = beginning(text).to_string();
    // that can take a while with many rules, and is not to hold up others
    let mut a = tokio::task::spawn_blocking(move || filing.assign(&text, from)).await?;
    a.tags.extend(
        crate::sql::scalar::<i64>("SELECT id FROM tags WHERE is_inbox_tag = 1")
            .fetch_all(&st.pool)
            .await?,
    );
    a.tags.sort_unstable();
    a.tags.dedup();
    Ok(a)
}

/// What a document may be given, for somebody who looks at it. `has` is what it has.
pub async fn suggest(
    st: &AppState,
    u: &crate::auth::AuthUser,
    text: &str,
    has: &Assigned,
) -> Result<Value> {
    let from = has.correspondent;
    let filing = Filing::load(st, Some(u)).await?;
    let text = beginning(text).to_string();
    let (mut fits, new, mut days) = tokio::task::spawn_blocking(move || {
        let fits = filing.fits(&text, from);
        let new = (from.is_none() && fits.correspondents.is_empty())
            .then(|| sender::stranger(&text))
            .flatten();
        let days: Vec<String> = dates::offered(&text)
            .iter()
            .map(|d| d.to_string())
            .collect();
        (fits, new, days)
    })
    .await?;
    for l in [
        &mut fits.correspondents,
        &mut fits.types,
        &mut fits.paths,
        &mut fits.tags,
    ] {
        l.sort_unstable();
        l.dedup();
    }
    // who has chosen one does not need others to choose from
    let types = match has.document_type {
        None => fits.likely_types,
        Some(_) => fits.types,
    };
    let mut seen = HashSet::new();
    days.retain(|d| seen.insert(d.clone()));
    days.truncate(5);
    // one that is there already, but is not to be found by itself, is no new one
    let new = match new.filter(|_| u.can("add_correspondent")) {
        Some(name) => {
            let there: i64 = crate::sql::scalar(
                "SELECT count(*) FROM correspondents WHERE name = ? COLLATE NOCASE",
            )
            .bind(&name)
            .fetch_one(&st.pool)
            .await?;
            (there == 0).then_some(name)
        }
        None => None,
    };
    Ok(
        json!({"correspondents": fits.correspondents, "tags": fits.tags, "document_types": types, "storage_paths": fits.paths, "dates": days, "new_correspondent": new}),
    )
}

/// Gives documents what they do not have yet: a correspondent, type or storage path where there is none, and more tags.
/// What somebody chose stays, but a date that is a birthday is replaced. Returns those that got something.
pub async fn fill_in(st: &AppState, u: &crate::auth::AuthUser, docs: &[i64]) -> Result<Vec<i64>> {
    let filing = Arc::new(Filing::load(st, Some(u)).await?);
    let mut changed = vec![];
    for some in docs.chunks(100) {
        let rows = crate::sql::query(format!("SELECT id, content, substr(created, 1, 10) AS day, substr(added, 1, 10) AS added, correspondent_id, document_type_id, storage_path_id FROM documents WHERE id {IN_IDS}"))
            .bind(id_list(some))
            .fetch_all(&st.pool)
            .await?;
        // a birthday that was taken for the date
        let mut redated = vec![];
        for r in &rows {
            let (text, day): (&str, &str) = (r.get("content"), r.get("day"));
            let Ok(day) = day.parse::<chrono::NaiveDate>() else {
                continue;
            };
            if dates::is_birthday(&st.pool, text, day).await? {
                let new = dates::of_document(&st.pool, text).await?;
                let new = new.map_or_else(|| r.get("added"), |d| d.to_string());
                redated.push((r.get::<i64, _>("id"), day.to_string(), new));
            }
        }
        let filing = filing.clone();
        let found: Vec<(i64, Assigned)> = tokio::task::spawn_blocking(move || {
            rows.iter()
                .map(|r| {
                    let from = r.get("correspondent_id");
                    (r.get("id"), filing.assign(r.get("content"), from))
                })
                .collect()
        })
        .await?;
        let mut tx = st.pool.begin().await?;
        let mut dated = HashSet::new();
        for (id, old, new) in redated {
            let n = crate::sql::query("UPDATE documents SET created = ? WHERE id = ? AND substr(created, 1, 10) = ? AND created <> ?1")
                .bind(new)
                .bind(id)
                .bind(old)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            if n > 0 {
                dated.insert(id);
            }
        }
        for (id, a) in found {
            // asked for again here: somebody may have been faster
            let mut n = crate::sql::query("UPDATE documents SET correspondent_id = coalesce(correspondent_id, ?1), document_type_id = coalesce(document_type_id, ?2), storage_path_id = coalesce(storage_path_id, ?3) WHERE id = ?4 AND (correspondent_id IS NULL AND ?1 IS NOT NULL OR document_type_id IS NULL AND ?2 IS NOT NULL OR storage_path_id IS NULL AND ?3 IS NOT NULL)")
                .bind(a.correspondent)
                .bind(a.document_type)
                .bind(a.storage_path)
                .bind(id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            n += crate::sql::query("INSERT OR IGNORE INTO document_tags (document_id, tag_id) SELECT ?, value FROM json_each(?)")
                .bind(id)
                .bind(id_list(&a.tags))
                .execute(&mut *tx)
                .await?
                .rows_affected();
            if n > 0 || dated.contains(&id) {
                crate::sql::query("UPDATE documents SET modified = ? WHERE id = ?")
                    .bind(crate::sql::now())
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                changed.push(id);
            }
        }
        tx.commit().await?;
    }
    Ok(changed)
}
