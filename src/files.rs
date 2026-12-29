//! Media-file layout, filename templating and safe renames.
use crate::state::AppState;
use anyhow::Result;
use std::path::{Path, PathBuf};

fn sanitize(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c == '/'
                || c == '\\'
                || c.is_control()
                || c == ':'
                || c == '*'
                || c == '?'
                || c == '"'
                || c == '<'
                || c == '>'
                || c == '|'
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let t = t.trim().trim_matches('.').to_string();
    if t.is_empty() { "_".into() } else { t }
}

/// File systems take names of 255 bytes, and letters beyond ASCII take several. What is left is for the ending, a number
/// to tell two of the same name apart, and the name a file has while it is written (`replace`).
const MAX_NAME: usize = 200;
fn shorten(name: &str) -> String {
    let mut end = name.len().min(MAX_NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name[..end].trim_end_matches([' ', '.']).to_string()
}

/// The name people get a document's file under: "2025-01-02 Power Company Bill.pdf" says more than "scan_0001.pdf".
/// `ending` with its dot.
pub fn public_name(
    created: &str,
    correspondent: Option<&str>,
    title: &str,
    ending: &str,
) -> String {
    let day: String = created.chars().take(10).collect();
    let parts = [Some(day.as_str()), correspondent, Some(title)];
    let name: Vec<&str> = parts
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    format!("{}{ending}", shorten(&sanitize(&name.join(" "))))
}

/// The ending of a stored file, with its dot.
pub fn ending(filename: &str) -> String {
    let ending = Path::new(filename).extension().and_then(|e| e.to_str());
    ending.map(|e| format!(".{e}")).unwrap_or_default()
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Render a `{var}` / `{{ var }}` template. Returns None if the template yields nothing usable.
pub fn render_template(tpl: &str, vars: &std::collections::HashMap<&str, String>) -> String {
    render_vars(&resolve_conditionals(tpl, vars), vars)
}

/// What a template can have in braces.
const VARIABLES: [&str; 22] = [
    "created",
    "created_year",
    "created_year_short",
    "created_month",
    "created_month_name",
    "created_month_name_short",
    "created_day",
    "added",
    "added_year",
    "added_year_short",
    "added_month",
    "added_month_name",
    "added_month_name_short",
    "added_day",
    "title",
    "correspondent",
    "document_type",
    "tag_list",
    "owner_username",
    "asn",
    "original_name",
    "doc_pk",
];

/// Whether all of a template will be understood. What is not is left out of the names of files, which nobody sees until
/// the files are there.
pub fn check_template(tpl: &str) -> Result<(), String> {
    let known = |name: &str| {
        let name = name.trim();
        if let Some((_, filter)) = name.split_once('|') {
            return Err(format!("Filters are not supported: |{}", filter.trim()));
        }
        match VARIABLES.contains(&name.strip_prefix("document.").unwrap_or(name)) {
            true => Ok(()),
            false => Err(format!(
                "Invalid variable detected: {name:?}. There are {}.",
                VARIABLES.join(", ")
            )),
        }
    };
    let mut rest = tpl;
    while let Some(at) = rest.find('{') {
        let (open, close) = match &rest[at..] {
            r if r.starts_with("{{") => (2, "}}"),
            r if r.starts_with("{%") => (2, "%}"),
            _ => (1, "}"),
        };
        let inside = &rest[at + open..];
        let end = inside
            .find(close)
            .ok_or_else(|| format!("{close:?} is missing."))?;
        let what = inside[..end].trim();
        match (close, what) {
            ("%}", "else" | "endif") => {}
            ("%}", _) => match what.strip_prefix("if ") {
                Some(c) => known(c.trim().strip_prefix("not ").unwrap_or(c))?,
                None => return Err(format!("Not supported: {{% {what} %}}")),
            },
            _ => known(what)?,
        }
        rest = &inside[end + close.len()..];
    }
    Ok(())
}

/// `{% if var %}a{% else %}b{% endif %}` (no nesting): keeps the branch selected by whether `var` has a value.
fn resolve_conditionals(tpl: &str, vars: &std::collections::HashMap<&str, String>) -> String {
    let truthy = |name: &str| {
        let (neg, name) = name
            .trim()
            .strip_prefix("not ")
            .map(|n| (true, n.trim()))
            .unwrap_or((false, name.trim()));
        let name = name.strip_prefix("document.").unwrap_or(name);
        let v = vars
            .get(name)
            .map(|v| !v.is_empty() && v != "-none-")
            .unwrap_or(false);
        v != neg
    };
    let mut out = String::new();
    let mut rest = tpl;
    while let Some(start) = rest.find("{%") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find("%}") else {
            break;
        };
        let tag = rest[start + 2..start + end].trim();
        let after = &rest[start + end + 2..];
        if let Some(cond) = tag.strip_prefix("if ") {
            let Some(close) = after.find("{% endif %}") else {
                rest = after;
                continue;
            };
            let body = &after[..close];
            let (yes, no) = body.split_once("{% else %}").unwrap_or((body, ""));
            out.push_str(if truthy(cond) { yes } else { no });
            rest = &after[close + "{% endif %}".len()..];
        } else {
            rest = after; // unknown tag: dropped
        }
    }
    out.push_str(rest);
    out
}

fn render_vars(tpl: &str, vars: &std::collections::HashMap<&str, String>) -> String {
    let mut out = String::new();
    let b: Vec<char> = tpl.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '{' {
            let double = i + 1 < b.len() && b[i + 1] == '{';
            let (open, close) = if double { (2, "}}") } else { (1, "}") };
            let rest: String = b[i + open..].iter().collect();
            if let Some(end) = rest.find(close) {
                let name = rest[..end].trim();
                let name = name.split('|').next().unwrap_or("").trim();
                let name = name.strip_prefix("document.").unwrap_or(name);
                out.push_str(&vars.get(name).map(|v| sanitize(v)).unwrap_or_default());
                i += open + rest[..end].chars().count() + close.len();
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

pub async fn template_vars(
    st: &AppState,
    id: i64,
) -> Result<Option<std::collections::HashMap<&'static str, String>>> {
    let Some(r) = crate::sql::query("SELECT d.title, d.created, d.added, d.original_filename, d.archive_serial_number AS asn, c.name AS corr, t.name AS dtype, u.username AS owner FROM documents d LEFT JOIN correspondents c ON c.id = d.correspondent_id LEFT JOIN document_types t ON t.id = d.document_type_id LEFT JOIN users u ON u.id = d.owner_id WHERE d.id = ?").bind(id).fetch_optional(&st.pool).await? else { return Ok(None) };
    let tags: Vec<String> = crate::sql::scalar("SELECT t.name FROM document_tags dt JOIN tags t ON t.id = dt.tag_id WHERE dt.document_id = ? ORDER BY t.name").bind(id).fetch_all(&st.pool).await?;
    let mut v = std::collections::HashMap::new();
    let created: String = r.get("created");
    let added: String = r.get("added");
    for (p, d) in [("created", &created), ("added", &added)] {
        let d10: String = d.chars().take(10).collect();
        let nd = chrono::NaiveDate::parse_from_str(&d10, "%Y-%m-%d").unwrap_or_default();
        use chrono::Datelike;
        v.insert(p, d10.clone());
        let (y, m, dd) = (nd.year(), nd.month(), nd.day());
        let month = MONTHS[(m - 1) as usize];
        let names: [&'static str; 6] = if p == "created" {
            [
                "created_year",
                "created_year_short",
                "created_month",
                "created_month_name",
                "created_month_name_short",
                "created_day",
            ]
        } else {
            [
                "added_year",
                "added_year_short",
                "added_month",
                "added_month_name",
                "added_month_name_short",
                "added_day",
            ]
        };
        let values = [
            y.to_string(),
            format!("{:02}", y % 100),
            format!("{m:02}"),
            month.to_string(),
            month[..3].to_string(),
            format!("{dd:02}"),
        ];
        v.extend(names.into_iter().zip(values));
    }
    v.insert("title", r.get("title"));
    v.insert("doc_pk", format!("{id:07}"));
    let sent: Option<String> = r.get("original_filename");
    let stem = sent.as_deref().and_then(|n| Path::new(n).file_stem());
    v.insert(
        "original_name",
        stem.map_or_else(|| "-none-".into(), |s| s.to_string_lossy().into_owned()),
    );
    v.insert(
        "correspondent",
        r.get::<Option<String>, _>("corr")
            .unwrap_or_else(|| "-none-".into()),
    );
    v.insert(
        "document_type",
        r.get::<Option<String>, _>("dtype")
            .unwrap_or_else(|| "-none-".into()),
    );
    v.insert("tag_list", tags.join(","));
    v.insert(
        "owner_username",
        r.get::<Option<String>, _>("owner")
            .unwrap_or_else(|| "-none-".into()),
    );
    v.insert(
        "asn",
        r.get::<Option<i64>, _>("asn")
            .map(|a| format!("{a:07}"))
            .unwrap_or_else(|| "-none-".into()),
    );
    Ok(Some(v))
}

fn ext_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default()
}

/// Held from choosing a free name until a file has it: otherwise two documents with the same title,
/// taken in at the same time, would choose the same one, and the second would replace the first.
static NAMES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
pub async fn names() -> tokio::sync::MutexGuard<'static, ()> {
    NAMES.lock().await
}

/// Desired relative name (without collision handling) for a document, or None when naming is by id.
async fn desired(st: &AppState, id: i64, ext: &str) -> Result<Option<String>> {
    let tpl: Option<String> = crate::sql::scalar("SELECT s.path FROM documents d JOIN storage_paths s ON s.id = d.storage_path_id WHERE d.id = ?").bind(id).fetch_optional(&st.pool).await?
        .filter(|p: &String| !p.is_empty()).or_else(|| st.cfg.filename_format());
    let Some(tpl) = tpl else { return Ok(None) };
    let Some(vars) = template_vars(st, id).await? else {
        return Ok(None);
    };
    let rendered = render_template(&tpl, &vars);
    let parts: Vec<String> = rendered
        .split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .map(|p| shorten(&sanitize(p)))
        .collect();
    if parts.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!("{}{ext}", parts.join("/"))))
}

pub fn unique(dir: &Path, rel: &str, own: Option<&str>) -> String {
    if Some(rel) == own || !dir.join(rel).exists() {
        return rel.to_string();
    }
    let (stem, ext) = match rel.rfind('.') {
        Some(i) if !rel[i..].contains('/') => (&rel[..i], &rel[i..]),
        _ => (rel, ""),
    };
    // there is always a free one: whoever got a name that is taken would write over another document
    (1u64..)
        .map(|n| format!("{stem}_{n:02}{ext}"))
        .find(|c| Some(c.as_str()) == own || !dir.join(c).exists())
        .unwrap_or_else(|| rel.to_string())
}

/// Gives a file a second name, so that it is found under the old one until the database knows the new one, whatever happens in
/// between. Not every file system can do this: there it is moved at once.
fn also_as(from: &Path, to: &Path) -> Result<()> {
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    match std::fs::hard_link(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e.into()),
        Err(_) => move_file(from, to),
    }
}
/// Takes one of the two names away again, or moves the file back to `keep` if that is not one of them.
fn only_as(keep: &Path, gone: &Path) {
    if keep.exists() {
        let _ = std::fs::remove_file(gone);
    } else {
        let _ = move_file(gone, keep);
    }
}

fn move_file(from: &Path, to: &Path) -> Result<()> {
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    if std::fs::rename(from, to).is_err() {
        std::fs::copy(from, to)?;
        std::fs::remove_file(from)?;
    }
    Ok(())
}

fn prune_empty_dirs(mut dir: PathBuf, root: &Path) {
    while dir != root && dir.starts_with(root) {
        if std::fs::remove_dir(&dir).is_err() {
            break;
        }
        if !dir.pop() {
            break;
        }
    }
}

/// Re-apply the filename template after metadata changed. If the DB update fails the files keep their old names.
pub async fn refresh_filename(st: &AppState, id: i64) -> Result<()> {
    let _names = names().await;
    let Some(r) =
        crate::sql::query("SELECT filename, archive_filename FROM documents WHERE id = ?")
            .bind(id)
            .fetch_optional(&st.pool)
            .await?
    else {
        return Ok(());
    };
    let cur: String = r.get("filename");
    let cur_arch: Option<String> = r.get("archive_filename");
    if cur.is_empty() {
        // still being taken in; it gets its name there
        return Ok(());
    }
    let (odir, adir) = (st.cfg.originals_dir(), st.cfg.archive_dir());
    let Some(want) = desired(st, id, &ext_of(&cur)).await? else {
        return Ok(());
    };
    let new = unique(&odir, &want, Some(&cur));
    let new_arch = match &cur_arch {
        Some(a) => {
            let w = desired(st, id, ".pdf").await?.unwrap_or_else(|| a.clone());
            Some(unique(&adir, &w, Some(a)))
        }
        None => None,
    };
    if new == cur && new_arch == cur_arch {
        return Ok(());
    }
    let mut moved: Vec<(PathBuf, PathBuf)> = vec![];
    let result: Result<()> = (|| {
        if new != cur {
            also_as(&odir.join(&cur), &odir.join(&new))?;
            moved.push((odir.join(&cur), odir.join(&new)));
        }
        if let (Some(a), Some(n)) = (&cur_arch, &new_arch)
            && a != n
        {
            also_as(&adir.join(a), &adir.join(n))?;
            moved.push((adir.join(a), adir.join(n)));
        }
        Ok(())
    })();
    let db = match result {
        Ok(()) => crate::sql::query(
            "UPDATE documents SET filename = ?, archive_filename = ? WHERE id = ?",
        )
        .bind(&new)
        .bind(&new_arch)
        .bind(id)
        .execute(&st.pool)
        .await
        .map(|_| ()),
        Err(e) => Err(e),
    };
    if let Err(e) = db {
        for (old, new) in moved.iter().rev() {
            only_as(old, new);
        }
        return Err(e);
    }
    for (old, new) in &moved {
        only_as(new, old);
    }
    if let Some(p) = odir.join(&cur).parent() {
        prune_empty_dirs(p.to_path_buf(), &odir);
    }
    if let Some(a) = &cur_arch
        && let Some(p) = adir.join(a).parent()
    {
        prune_empty_dirs(p.to_path_buf(), &adir);
    }
    Ok(())
}

/// The same for many documents, of which only those are looked at whose name can depend on anything. Moving the files of a
/// large archive takes a while and nobody has to wait for it, so more than a few are done in the background.
pub async fn refresh_filenames(st: &AppState, ids: Vec<i64>) -> Result<()> {
    use crate::api::util::{IN_IDS, id_list};
    let by_path = match st.cfg.filename_format() {
        Some(_) => "",
        None => " AND storage_path_id IS NOT NULL",
    };
    let ids: Vec<i64> = crate::sql::scalar(format!(
        "SELECT id FROM documents WHERE id {IN_IDS}{by_path}"
    ))
    .bind(id_list(&ids))
    .fetch_all(&st.pool)
    .await?;
    let st = st.clone();
    let background = ids.len() > 50;
    let all = async move {
        for id in ids {
            if let Err(e) = refresh_filename(&st, id).await {
                tracing::warn!("the files of document {id} keep their old names: {e:#}");
            }
        }
    };
    match background {
        true => drop(tokio::spawn(all)),
        false => all.await,
    }
    Ok(())
}

/// Choose the stored filename for a freshly ingested original. Hold `names` until it is written.
pub async fn initial_names(
    st: &AppState,
    id: i64,
    ext: &str,
    has_archive: bool,
) -> Result<(String, Option<String>)> {
    let odir = st.cfg.originals_dir();
    let orig = match desired(st, id, ext).await? {
        Some(w) => unique(&odir, &w, None),
        None => unique(&odir, &format!("{id:07}{ext}"), None),
    };
    let arch = if has_archive {
        let adir = st.cfg.archive_dir();
        Some(match desired(st, id, ".pdf").await? {
            Some(w) => unique(&adir, &w, None),
            None => unique(&adir, &format!("{id:07}.pdf"), None),
        })
    } else {
        None
    };
    Ok((orig, arch))
}

/// Put `data` in the place of the file `path` in one go: a reader gets the old or the new one, and a
/// crash or a full disk leaves the old one as it was.
pub async fn replace(path: PathBuf, data: impl AsRef<[u8]> + Send + 'static) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        let mut tmp = path.clone().into_os_string();
        tmp.push(format!(".{}.tmp", uuid::Uuid::new_v4().simple()));
        let tmp = PathBuf::from(tmp);
        let done = std::fs::File::create(&tmp).and_then(|mut f| {
            f.write_all(data.as_ref())?;
            f.sync_all()?;
            std::fs::rename(&tmp, &path)?;
            // the new name has to survive a power cut, too; not every file system can do this
            if let Some(d) = path.parent().and_then(|d| std::fs::File::open(d).ok()) {
                let _ = d.sync_all();
            }
            Ok(())
        });
        if done.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        Ok(done?)
    })
    .await?
}

pub async fn purge_document(st: &AppState, id: i64) -> Result<()> {
    purge_documents(st, &[id]).await
}

/// Delete documents for good. The files go first: whatever comes in between, what is left is still in the trash and can be
/// deleted again.
pub async fn purge_documents(st: &AppState, ids: &[i64]) -> Result<()> {
    use crate::api::util::{IN_IDS, id_list};
    for some in ids.chunks(200) {
        let list = id_list(some);
        let rows = crate::sql::query(format!(
            "SELECT id, filename, archive_filename FROM documents WHERE id {IN_IDS}"
        ))
        .bind(&list)
        .fetch_all(&st.pool)
        .await?;
        let mut files = vec![];
        for r in rows {
            let id: i64 = r.get("id");
            // empty while it is still being taken in
            let name: String = r.get::<Option<String>, _>("filename").unwrap_or_default();
            if !name.is_empty() {
                files.push(st.cfg.originals_dir().join(name));
            }
            if let Some(a) = r.get::<Option<String>, _>("archive_filename") {
                files.push(st.cfg.archive_dir().join(a));
            }
            files.push(st.cfg.thumbs_dir().join(format!("{id:07}.webp")));
        }
        tokio::task::spawn_blocking(move || {
            for f in files {
                if let Err(e) = std::fs::remove_file(&f)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::warn!("cannot delete {}: {e}", f.display());
                }
            }
        })
        .await?;
        let mut tx = st.pool.begin().await?;
        for sql in [
            "DELETE FROM documents WHERE id",
            "DELETE FROM documents_fts WHERE rowid",
            "DELETE FROM object_perms WHERE object_type = 'document' AND object_id",
        ] {
            crate::sql::query(format!("{sql} {IN_IDS}"))
                .bind(&list)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

pub async fn purge_expired_trash(st: &AppState) -> Result<()> {
    let cutoff =
        (chrono::Utc::now() - chrono::Duration::days(st.cfg.empty_trash_delay_days())).to_rfc3339();
    let ids: Vec<i64> = crate::sql::scalar(
        "SELECT id FROM documents WHERE deleted_at IS NOT NULL AND deleted_at < ?",
    )
    .bind(cutoff)
    .fetch_all(&st.pool)
    .await?;
    purge_documents(st, &ids).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mistakes_in_templates_are_found() {
        for good in [
            "",
            "plain",
            "{created_year}/{{ correspondent }}/{title}",
            "{{document.title}}{% if asn %} {{ asn }}{% else %}-{% endif %}{% if not correspondent %}x{% endif %}",
        ] {
            assert_eq!(check_template(good), Ok(()), "{good}");
        }
        for (bad, why) in [
            ("{{ nope }}", "nope"),
            ("{{ title|upper }}", "|upper"),
            ("{{ title }", "}}"),
            ("{title", "}"),
            ("{% for t in tags %}{% endfor %}", "for t in tags"),
            ("{% if nope %}{% endif %}", "nope"),
            ("{{ document.correspondent.name }}", "correspondent.name"),
        ] {
            let e = check_template(bad).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }

    #[test]
    fn files_are_given_away_under_a_name_that_says_what_they_are() {
        let name =
            |who, title| public_name("2025-01-02T00:00:00Z", who, title, &ending("a/7.x.png"));
        assert_eq!(
            name(Some("Bank Süd"), "Statement 1/2"),
            "2025-01-02 Bank Süd Statement 1_2.png"
        );
        assert_eq!(name(None, " "), "2025-01-02.png");
        assert!(name(None, &"ä".repeat(200)).len() <= 204);
        assert_eq!(ending("0000001"), "");
    }

    #[test]
    fn a_name_that_is_taken_is_never_given_again() {
        let dir = std::env::temp_dir().join(format!("wp-names-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pdf"), "").unwrap();
        for n in 1..10_001 {
            std::fs::write(dir.join(format!("a_{n:02}.pdf")), "").unwrap();
        }
        assert_eq!(unique(&dir, "a.pdf", None), "a_10001.pdf");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_has_both_names_until_one_is_chosen() {
        let dir = std::env::temp_dir().join(format!("wp-names-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, other) = (dir.join("a"), dir.join("new/b"), dir.join("c"));
        std::fs::write(&a, "one").unwrap();
        std::fs::write(&other, "two").unwrap();
        also_as(&a, &b).unwrap();
        assert!(a.exists() && b.exists());
        only_as(&b, &a);
        assert!(!a.exists());
        // where a file can have only one name it was moved, and moves back
        only_as(&a, &b);
        assert!(a.exists() || b.exists());
        // what is there already stays as it is
        let from = if a.exists() { &a } else { &b };
        assert!(also_as(from, &other).is_err());
        assert_eq!(std::fs::read(&other).unwrap(), b"two");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn long_names_fit_the_file_system() {
        assert_eq!(shorten("Rechnung"), "Rechnung");
        assert_eq!(shorten(&"x".repeat(300)).len(), MAX_NAME);
        // never in the middle of a letter, and without a dot or space at the end
        assert_eq!(shorten(&"ß".repeat(150)), "ß".repeat(100));
        assert_eq!(shorten(&format!("a{}", "ß".repeat(150))).len(), 199);
        assert_eq!(
            shorten(&format!("{}. .{}", "x".repeat(197), "y".repeat(50))).len(),
            197
        );
    }
    #[test]
    fn templates() {
        let mut v = std::collections::HashMap::new();
        v.insert("correspondent", "ACME/GmbH".to_string());
        v.insert("title", "Rechnung: 1".to_string());
        v.insert("created_year", "2024".to_string());
        assert_eq!(
            render_template("{{ created_year }}/{correspondent}/{{ title }}", &v),
            "2024/ACME_GmbH/Rechnung_ 1"
        );
        assert_eq!(render_template("{unknown}x", &v), "x");
        v.insert("document_type", "-none-".to_string());
        assert_eq!(
            render_template(
                "{% if correspondent %}{{ correspondent }}{% else %}nobody{% endif %}/{% if document_type %}T{% else %}untyped{% endif %}",
                &v
            ),
            "ACME_GmbH/untyped"
        );
        assert_eq!(
            render_template("{% if not document_type %}x{% endif %}", &v),
            "x"
        );
    }
}
