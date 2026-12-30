//! Measures how well documents are filed by themselves, with those of this archive: `whitepaper evaluate`. It learns from the
//! older ones, files the newer ones as if they had just arrived, and compares that with how they are filed. Changes nothing.
use crate::{classifier, dates, filing::Filing, state::AppState};
use anyhow::Result;
use std::{
    collections::{HashMap, HashSet},
    fmt,
    time::{Duration, Instant},
};

/// Below that a share says little.
const FEWEST: usize = 20;
/// Most documents that are filed for it.
const MOST: usize = 1000;

/// How often a label of one kind, or the date, was found.
#[derive(Default, Debug, PartialEq)]
pub struct Found {
    pub right: usize,
    pub wrong: usize,
    /// Left empty, though there is one it could have known.
    pub missed: usize,
    /// It was the first document of its kind and could not be known, ...
    pub first: usize,
    /// ... and got something else.
    pub first_wrong: usize,
}

impl Found {
    fn count(&mut self, got: Option<i64>, is: Option<i64>, known: &HashSet<i64>) {
        match (got, is) {
            // nobody has filed it, so nobody knows
            (_, None) => {}
            // also the first of a correspondent, whose name is enough
            (Some(got), Some(is)) if got == is => self.right += 1,
            (_, Some(is)) if !known.contains(&is) => {
                self.first += 1;
                self.first_wrong += usize::from(got.is_some());
            }
            (Some(_), _) => self.wrong += 1,
            (None, _) => self.missed += 1,
        }
    }
}

#[derive(Default, Debug)]
pub struct Report {
    pub learned: usize,
    pub filed: usize,
    learning: Duration,
    filing: Duration,
    pub correspondent: Found,
    pub document_type: Found,
    pub storage_path: Found,
    /// Here `wrong` are those given too many.
    pub tags: Found,
    pub date: Found,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.filed == 0 {
            return write!(
                f,
                "There are {} documents outside the inbox. With fewer than {FEWEST} there is nothing to measure.",
                self.learned
            );
        }
        writeln!(
            f,
            "Learned from {} documents in {:.2} s, then filed the {} newest as if they had just arrived, in {:.1} ms each.\n",
            self.learned,
            self.learning.as_secs_f32(),
            self.filed,
            self.filing.as_secs_f32() * 1000.0 / self.filed as f32
        )?;
        writeln!(
            f,
            "{:<16}{:>14}{:>14}{:>14}",
            "", "right", "wrong", "not found"
        )?;
        for (name, l) in [
            ("Correspondent", &self.correspondent),
            ("Document type", &self.document_type),
            ("Storage path", &self.storage_path),
            ("Tags", &self.tags),
            ("Date", &self.date),
        ] {
            let all = l.right + l.wrong + l.missed;
            if all + l.first == 0 {
                continue;
            }
            write!(f, "{name:<16}")?;
            for n in [l.right, l.wrong, l.missed] {
                let share = 100.0 * n as f32 / all.max(1) as f32;
                write!(f, "{:>14}", format!("{n} ({share:.0} %)"))?;
            }
            if l.first > 0 {
                write!(f, "   {} more were the first of their kind", l.first)?;
                if l.first_wrong > 0 {
                    write!(f, ", {} of them got a wrong one", l.first_wrong)?;
                }
            }
            writeln!(f)?;
        }
        write!(
            f,
            "\nThis goes by how the documents are filed now: a mistake nobody has corrected counts as right."
        )
    }
}

pub async fn run(st: &AppState) -> Result<Report> {
    let all = classifier::checked(&st.pool).await?;
    if all.len() < FEWEST {
        return Ok(Report {
            learned: all.len(),
            ..Default::default()
        });
    }
    let (old, new) = all.split_at(all.len() - (all.len() / 5).min(MOST));
    let mut r = Report {
        learned: old.len(),
        filed: new.len(),
        ..Default::default()
    };
    let at = Instant::now();
    let model = classifier::learn_before(&st.pool, new[0]).await?;
    r.learning = at.elapsed();
    let filing = Filing::load(st, None).await?.with(model);

    // what it could have known
    let known = async |sql: &str| -> Result<HashSet<i64>> {
        let l = crate::sql::scalar::<i64>(sql).bind(new[0]);
        Ok(l.fetch_all(&st.pool).await?.into_iter().collect())
    };
    let of = |column: &str| {
        format!(
            "SELECT DISTINCT {column} FROM documents WHERE id < ? AND {column} IS NOT NULL AND deleted_at IS NULL"
        )
    };
    let correspondents = known(&of("correspondent_id")).await?;
    let types = known(&of("document_type_id")).await?;
    let paths = known(&of("storage_path_id")).await?;
    let tags = known("SELECT DISTINCT tag_id FROM document_tags WHERE document_id < ?").await?;

    let mut has: HashMap<i64, Vec<i64>> = HashMap::new();
    for (d, t) in crate::sql::query_as::<(i64, i64)>(
        "SELECT document_id, tag_id FROM document_tags WHERE document_id >= ?",
    )
    .bind(new[0])
    .fetch_all(&st.pool)
    .await?
    {
        has.entry(d).or_default().push(t);
    }
    for id in new {
        // one after the other: texts can be long
        let Some(d) = crate::sql::query("SELECT content, correspondent_id, document_type_id, storage_path_id, substr(created, 1, 10) AS day FROM documents WHERE id = ?")
            .bind(id)
            .fetch_optional(&st.pool)
            .await?
        else {
            continue;
        };
        let text: &str = d.get("content");
        let at = Instant::now();
        let got = filing.assign(text, None);
        let day = dates::of_document(&st.pool, text).await?;
        r.filing += at.elapsed();
        (r.correspondent).count(
            got.correspondent,
            d.get("correspondent_id"),
            &correspondents,
        );
        (r.document_type).count(got.document_type, d.get("document_type_id"), &types);
        (r.storage_path).count(got.storage_path, d.get("storage_path_id"), &paths);
        let is = has.remove(id).unwrap_or_default();
        for t in &is {
            if got.tags.contains(t) {
                r.tags.right += 1;
            } else if !tags.contains(t) {
                r.tags.first += 1;
            } else {
                r.tags.missed += 1;
            }
        }
        r.tags.wrong += got.tags.iter().filter(|t| !is.contains(t)).count();
        match day {
            Some(day) if day.to_string() == d.get::<&str, _>("day") => r.date.right += 1,
            Some(_) => r.date.wrong += 1,
            None => r.date.missed += 1,
        }
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn measures_with_documents_it_has_not_learned_from() {
        let dir = std::env::temp_dir().join(format!("wp-evaluate-{}", uuid::Uuid::new_v4()));
        let st = AppState {
            pool: crate::db::connect(&dir.join("w.db")).await.unwrap(),
            cfg: std::sync::Arc::new(crate::config::Config::from_env().unwrap()),
            wake: Default::default(),
            import: Default::default(),
        };
        let r = run(&st).await.unwrap();
        assert!(r.to_string().contains("nothing to measure"));
        for (table, name, how) in [
            ("correspondents", "Stadtwerke Musterstadt", 6),
            ("correspondents", "Autohaus Beispiel", 6),
            ("correspondents", "Neue Versicherung", 6),
            ("document_types", "Rechnung", 6),
            ("document_types", "Vertrag", 6),
            ("tags", "Auto", 6),
        ] {
            crate::sql::query(format!(
                "INSERT INTO {table} (name, matching_algorithm) VALUES (?, ?)"
            ))
            .bind(name)
            .bind(how)
            .execute(&st.pool)
            .await
            .unwrap();
        }
        for i in 1..=50i64 {
            // every third is from the second, and the last two from somebody new, whose name one of them has
            let (who, name) = match i {
                49 => (3, "Neue Versicherung"),
                50 => (3, "Unbekannt"),
                _ if i % 3 == 0 => (2, "Autohaus Beispiel"),
                _ => (1, "Stadtwerke Musterstadt"),
            };
            let (kind, word) = [(2, "Vertrag"), (1, "Rechnung")][i as usize % 2];
            let text = format!("{name}\nDatum: 0{}.03.2024\n{word} Nummer {i}", i % 9 + 1);
            crate::sql::query("INSERT INTO documents (id, content, mime_type, checksum, created, modified, added, correspondent_id, document_type_id) VALUES (?, ?, 'text/plain', ?, ?, '2025-01-01', '2025-01-01', ?, ?)")
                .bind(i).bind(text).bind(i.to_string()).bind(format!("2024-03-0{}", i % 9 + 1)).bind(who).bind(kind)
                .execute(&st.pool).await.unwrap();
            if who == 2 {
                crate::sql::query("INSERT INTO document_tags (document_id, tag_id) VALUES (?, 1)")
                    .bind(i)
                    .execute(&st.pool)
                    .await
                    .unwrap();
            }
        }
        let r = run(&st).await.unwrap();
        assert_eq!((r.learned, r.filed), (40, 10));
        let c = &r.correspondent;
        assert_eq!((c.right, c.wrong, c.missed, c.first), (9, 0, 0, 1), "{r}");
        assert_eq!(r.document_type.right, 10, "{r}");
        assert_eq!((r.tags.right, r.tags.wrong, r.tags.missed), (3, 0, 0));
        assert_eq!(r.date.right, 10);
        assert_eq!(r.storage_path, Found::default());
        assert!(r.to_string().contains("10 (100 %)"), "{r}");
        // and it is not what documents are filed with from now on
        assert!(classifier::model().fingerprint.is_empty());
        let kept: i64 = crate::sql::scalar("SELECT count(*) FROM classifier_model")
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert_eq!(kept, 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
