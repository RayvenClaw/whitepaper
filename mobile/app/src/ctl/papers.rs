//! What can be done with documents on the server: their files, who may see them, several at once.
use super::manage::KINDS;
use super::panel::*;
use super::*;
use crate::{Cell, CellKind, Panel};
use whitepaper_mobile_core::{store::field_text, views};

/// Looks of a cleaned page, as the server calls them.
const LOOKS: [(&str, &str); 4] = [
    ("original", "As it was sent"),
    ("color", "Colour, white paper"),
    ("gray", "Grey"),
    ("bw", "Black and white"),
];
const LEVELS: [&str; 3] = ["No access", "Can view", "Can view and change"];

/// The conditions a custom field can be filtered by: what the server calls it, its name, whether it needs a value.
fn conditions(kind: &str) -> Vec<(&'static str, &'static str, bool)> {
    let mut l = match kind {
        "integer" | "float" => vec![
            ("exact", "is", true),
            ("gte", "is at least", true),
            ("lte", "is at most", true),
        ],
        "date" => vec![
            ("exact", "is", true),
            ("gte", "is from", true),
            ("lte", "is until", true),
        ],
        "boolean" | "select" => vec![("exact", "is", true)],
        "documentlink" => vec![],
        // amounts are kept as text, "EUR12.50"
        _ => vec![("icontains", "contains", true)],
    };
    l.push(("exists", "is on the document", false));
    l.push(("missing", "is not on the document", false));
    l
}

/// "1-2, 4" → [[1, 2], [4]]; `None` if it is not a list of pages from 1 to `max`.
fn pages(spec: &str, max: i64) -> Option<Vec<Vec<i64>>> {
    spec.split(',')
        .map(|p| {
            let (a, b) = p.split_once('-').unwrap_or((p, p));
            let (a, b): (i64, i64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
            (a >= 1 && a <= b && b <= max).then(|| (a..=b).collect())
        })
        .collect()
}

/// What was typed into the field of a custom field, as the server keeps it. An error says what is wrong.
fn typed_value(kind: &str, t: &str) -> std::result::Result<Value, String> {
    let t = t.trim();
    if t.is_empty() {
        return Ok(Value::Null);
    }
    Ok(match kind {
        "integer" => t
            .parse::<i64>()
            .map_err(|_| "must be a whole number")?
            .into(),
        "float" => t
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .ok_or("must be a number")?
            .into(),
        "date" if !util::valid_date(t) => return Err("must be a date like 2026-12-31".into()),
        "documentlink" => {
            let l: Option<Vec<i64>> = t
                .split([',', ' '])
                .map(|x| x.trim().trim_start_matches('#'))
                .filter(|x| !x.is_empty())
                .map(|x| x.parse().ok())
                .collect();
            l.ok_or("must be numbers of documents, with commas between them")?
                .into()
        }
        _ => t.into(),
    })
}

/// A value the way it is typed.
pub(super) fn typed_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(", "),
        v => v.to_string(),
    }
}

fn options(field: &Value) -> Vec<(Value, String)> {
    rows(&field["extra_data"]["select_options"])
        .iter()
        .map(|o| (o["id"].clone(), s(o, "label").to_string()))
        .collect()
}

impl Ctl {
    fn shown_doc(&self) -> Option<DocDetail> {
        let Shown::Doc(id) = self.shown.get() else {
            return None;
        };
        self.detail.borrow().clone().filter(|d| d.doc.id == id)
    }
    /// Do something with the document that is open. If it was opened just now, as soon as it was read: what is known until
    /// then is the one before it.
    pub(super) fn with_shown(self: &Rc<Self>, f: impl FnOnce(&Rc<Ctl>, DocDetail) + 'static) {
        if let Some(d) = self.shown_doc() {
            return f(self, d);
        }
        let Shown::Doc(id) = self.shown.get() else {
            return;
        };
        self.ask_store(
            move |s| s.detail(id),
            move |c, r| {
                let open = c.ui().get_page() == Page::Document && c.shown.get() == Shown::Doc(id);
                if let (Ok(Some(d)), true) = (r, open) {
                    f(c, d);
                }
            },
        );
    }

    // ---- everything else about one document ----

    pub(super) fn open_doc_more(self: &Rc<Self>, d: DocDetail) {
        let (id, n) = (d.doc.id, d.pages.unwrap_or(1));
        let change = d.can_change && self.can("change_document");
        let pdf = d.mime == "application/pdf";
        let scan = pdf || d.mime.starts_with("image/");
        let before = s(&d.raw, "modified").to_string();
        let me = self.account()["user"]["id"].as_i64();
        let owner = d.raw["owner"].as_i64();
        let mine = self.is_admin() || owner.is_none() || owner == me;
        self.open_board(
            Board::new("Document")
                .form(|_| json!({"remove": "", "split": "", "trash": false}))
                .view(move |c, o| {
                    let i = c.icons();
                    let mut l = vec![
                        c.nav("save", i.get_phone(), "Save the file", "Into a folder of this phone"),
                        c.nav("original", i.get_doc(), "Save the original", "The file as it was sent"),
                    ];
                    if c.can("view_sharelink") || c.can("add_sharelink") {
                        l.push(c.nav("links", i.get_share(), "Share link", "For somebody without an account"));
                    }
                    if change && mine {
                        l.push(c.nav("permissions", i.get_person(), "Permissions", "Who may see and change it"));
                    }
                    l.push(c.nav("similar", i.get_view(), "Similar documents", ""));
                    let mut out = vec![block("", l)];
                    if !change {
                        return out;
                    }
                    let mut l = vec![];
                    if pdf {
                        l.push(note("Turning and deleting pages changes the stored file, the original included."));
                        l.push(buttons("turn", &["Turn left", "Turn right", "Turn 180°"]));
                    }
                    if scan {
                        l.push(c.nav("clean", i.get_image(), "Clean up scan", "White paper, dark writing, no shadows"));
                        l.push(c.nav("cut", i.get_crop(), "Cut to the paper", "Straighten a page, or take a cut back"));
                    }
                    l.push(c.nav("again", i.get_sync(), "Read text again", "Replaces the text stored now"));
                    out.push(block("The file", l));
                    if pdf && n > 1 {
                        out.push(block("Pages", vec![
                            note(&format!("It has {n} pages.")),
                            exact(o, "remove", "Pages to delete", "Like 2, 5-7"),
                            danger("remove", "Delete pages"),
                        ]));
                        let mut l = vec![exact(o, "split", "Split into documents", "Like 1-2, 3")];
                        if c.can("delete_document") {
                            l.push(toggle(o, "trash", "Move this one to the trash after that", ""));
                        }
                        l.push(button("split", "Split"));
                        out.push(block("", l));
                    }
                    out
                })
                .act(move |c, o, k, v| {
                    let before = before.clone();
                    // a change of the file, asked for first
                    let run = |title: &str, text: &str, yes: &str, path: &'static str, b: Value| {
                        let before = before.clone();
                        let o = o.clone();
                        c.ask(title, text, yes, yes != "Turn", move |c| {
                            c.work(&o, move |c| c.call("POST", path, Some(&b)), move |c, _| {
                                c.close_board();
                                c.follow_doc(id, before);
                            })
                        });
                    };
                    match k {
                        "save" | "original" => c.save_file(id, k == "original"),
                        "links" => c.open_links(Some(id)),
                        "permissions" => c.open_permissions(vec![id]),
                        "similar" => c.open_similar(id),
                        "clean" => c.open_clean(id, before),
                        "cut" => c.open_cut(id, n, before),
                        "turn" => {
                            let degrees = [270, 90, 180][v.parse::<usize>().unwrap_or(0).min(2)];
                            run("Turn all pages?", "This changes the stored file, the original included.", "Turn",
                                "/api/documents/rotate/", json!({"documents": [id], "degrees": degrees}));
                        }
                        "again" => run("Read the text again?", "The text stored now is replaced.", "Read again",
                            "/api/documents/reprocess/", json!({"documents": [id]})),
                        "remove" => {
                            let spec = o.text("remove");
                            let Some(l) = pages(&spec, n) else {
                                return c.complain(o, &format!("Enter pages like 2, 5-7 (1 to {n})."));
                            };
                            let mut l: Vec<i64> = l.into_iter().flatten().collect();
                            l.sort_unstable();
                            l.dedup();
                            if l.len() as i64 >= n {
                                return c.complain(o, "At least one page has to stay.");
                            }
                            run(&format!("Delete {} for good?", count(l.len(), "page")),
                                "This changes the stored file, the original included, and cannot be undone.", "Delete",
                                "/api/documents/bulk_edit/",
                                json!({"documents": [id], "method": "delete_pages", "parameters": {"pages": l}}));
                        }
                        "split" => {
                            let Some(l) = pages(&o.text("split"), n) else {
                                return c.complain(o, &format!("Enter parts like 1-2, 3 (pages 1 to {n})."));
                            };
                            let trash = o.on("trash");
                            let (o, b) = (o.clone(), json!({"documents": [id], "method": "split", "parameters": {"pages": l, "delete_originals": trash}}));
                            let text = if trash { "This one goes to the trash." } else { "This one stays as it is." };
                            c.ask(&format!("Make {} of this one?", count(l.len(), "new document")), text, "Split", false, move |c| {
                                c.work(&o, move |c| c.call("POST", "/api/documents/bulk_edit/", Some(&b)), |c, _| {
                                    c.close_board();
                                    c.toast("The parts appear once the server has processed them.");
                                    c.sync_often();
                                })
                            });
                        }
                        _ => {}
                    }
                }),
        );
    }

    /// The server works on a document: show that, and take the result over when it is there.
    pub(super) fn follow_doc(self: &Rc<Self>, id: i64, before: String) {
        self.working.borrow_mut().push(id);
        self.show_working();
        let e = self.engine.clone();
        std::thread::spawn(wrap(
            move || e.follow(id, &before, &AtomicBool::new(false)),
            move |c, r| {
                let mut w = c.working.borrow_mut();
                if let Some(i) = w.iter().position(|d| *d == id) {
                    w.remove(i);
                }
                drop(w);
                c.show_working();
                c.refresh();
                match r {
                    Ok(true) if c.shown.get() == Shown::Doc(id) => {
                        c.reset_view();
                        c.fetch_and_show(id);
                        c.load_detail(id);
                        c.look_for_proposal(id);
                    }
                    Ok(_) | Err(NetError::Cancelled) => {}
                    Err(e) => c.toast(&e.to_string()),
                }
            },
        ));
    }
    pub(super) fn show_working(&self) {
        let Shown::Doc(id) = self.shown.get() else {
            return;
        };
        self.ui()
            .set_doc_processing(self.working.borrow().contains(&id));
    }

    fn save_file(self: &Rc<Self>, id: i64, original: bool) {
        self.ask_store(
            move |s| {
                let d = s.detail(id)?.context("This document is gone.")?;
                Ok(if original {
                    d.file_name
                } else {
                    s.outside_name(id)?.0
                })
            },
            move |c, r| match r {
                Ok(n) => {
                    let path = format!(
                        "/api/documents/{id}/download/{}",
                        if original { "?original=true" } else { "" }
                    );
                    c.save_from_server(path, None, &n);
                }
                Err(e) => c.toast(&util::say(&e)),
            },
        );
    }

    // ---- similar ones, neighbours, suggestions ----

    fn open_similar(self: &Rc<Self>, id: i64) {
        self.open_board(
            Board::new("Similar documents")
                .load(move |c| {
                    c.get(
                        "/api/documents/",
                        &[
                            ("more_like_id", id.to_string()),
                            ("page_size", "12".into()),
                            ("fields", "id,title,created,correspondent".into()),
                        ],
                    )
                })
                .view(|c, o| {
                    let mut l: Vec<Cell> = rows(&o.data.borrow())
                        .iter()
                        .map(|d| {
                            let who = c.name("correspondents", d["correspondent"].as_i64(), "");
                            let mut hint = vec![util::nice_date(s(d, "created")), who];
                            hint.retain(|h| !h.is_empty());
                            with_value(
                                c.nav("doc", c.icons().get_doc(), s(d, "title"), &hint.join(" · ")),
                                &d["id"].to_string(),
                            )
                        })
                        .collect();
                    if l.is_empty() {
                        l.push(note("Nothing similar was found."));
                    }
                    vec![block("", l)]
                })
                .act(|c, _, k, v| {
                    if k == "doc"
                        && let Ok(id) = v.parse()
                    {
                        c.close_boards();
                        c.open_doc(id);
                    }
                }),
        );
    }

    /// The documents of the list the open one belongs to.
    fn neighbours(&self) -> Vec<i64> {
        if self.tab.get() == Page::Inbox {
            self.inbox.ids()
        } else {
            self.docs.ids()
        }
    }
    pub(super) fn show_place(&self, id: i64) {
        let l = self.neighbours();
        let at = l.iter().position(|d| *d == id);
        let ui = self.ui();
        ui.set_doc_place(at.map_or("".into(), |i| format!("{} of {}", i + 1, l.len()).into()));
        ui.set_doc_has_previous(at.is_some_and(|i| i > 0));
        ui.set_doc_has_next(at.is_some_and(|i| i + 1 < l.len()));
        ui.set_edit_has_next(ui.get_doc_has_next());
    }
    /// The next one in the list, or the one before.
    pub(super) fn neighbour(&self, id: i64, by: i32) -> Option<i64> {
        let l = self.neighbours();
        let at = l.iter().position(|d| *d == id)? as i64 + by as i64;
        l.get(usize::try_from(at).ok()?).copied()
    }
    pub(super) fn step_doc(self: &Rc<Self>, by: i32) {
        let Shown::Doc(id) = self.shown.get() else {
            return;
        };
        if let Some(n) = self.neighbour(id, by) {
            let tab = self.ui().get_doc_tab();
            self.open_doc(n);
            self.ui().set_doc_tab(tab);
        }
    }

    /// What the server reads from the text of the open document, and whether its pages fit the paper. Quietly: without a
    /// connection there is nothing to see.
    pub(super) fn look_closer(self: &Rc<Self>, id: i64) {
        let ui = self.ui();
        ui.set_doc_suggestions(Default::default());
        ui.set_doc_proposal("".into());
        self.proposal.borrow_mut().clear();
        self.suggested.borrow_mut().take();
        self.show_working();
        if self.phone.network().is_none() || !self.can("change_document") {
            return;
        }
        // a paired phone that is not at home need not find that out with every document
        if self.desk_ui().get_paired() && util::unix_now() < self.away.get() {
            return;
        }
        let e = self.engine.clone();
        std::thread::spawn(wrap(
            move || e.ask_home(|c| c.get(&format!("/api/documents/{id}/suggestions/"), &[])),
            move |c, r| {
                if matches!(r, Err(NetError::Offline(_))) {
                    c.away.set(util::unix_now() + 300);
                }
                if c.shown.get() == Shown::Doc(id)
                    && let Ok(v) = r
                {
                    *c.suggested.borrow_mut() = Some(v);
                    c.show_suggestions();
                }
            },
        ));
        self.look_for_proposal(id);
    }

    /// As far as the document does not have it already: the text, the field, the value.
    fn suggestions(&self) -> Vec<(String, &'static str, Value)> {
        let (Some(v), Some(d)) = (self.suggested.borrow().clone(), self.shown_doc()) else {
            return vec![];
        };
        if !d.can_change {
            return vec![];
        }
        let mut out = vec![];
        for (key, kind, field, what) in [
            ("tags", "tags", "tag", "Tag"),
            (
                "correspondents",
                "correspondents",
                "correspondent",
                "Correspondent",
            ),
            ("document_types", "document_types", "document_type", "Type"),
            (
                "storage_paths",
                "storage_paths",
                "storage_path",
                "Storage path",
            ),
        ] {
            for id in ints(&v[key]) {
                let has = match field {
                    "tag" => d.doc.tags.contains(&id),
                    f => d.raw[f].as_i64() == Some(id),
                };
                let known = self.entity(kind, id).map(|e| e.name);
                if let (false, Some(n)) = (has, known) {
                    out.push((format!("{what}: {n}"), field, id.into()));
                }
            }
        }
        let new = s(&v, "new_correspondent");
        let known = |e: &Entity| e.name.to_lowercase() == new.to_lowercase();
        if !new.is_empty()
            && d.doc.correspondent.is_none()
            && !self.kind("correspondents").iter().any(known)
        {
            out.push((
                format!("New correspondent: {new}"),
                "new_correspondent",
                new.into(),
            ));
        }
        for day in v["dates"].as_array().into_iter().flatten() {
            let day = day.as_str().unwrap_or("");
            if util::valid_date(day) && day != d.doc.created {
                out.push((
                    format!("Date: {}", util::nice_date(day)),
                    "created",
                    day.into(),
                ));
            }
        }
        out
    }
    pub(super) fn show_suggestions(&self) {
        let l = self.suggestions().into_iter().map(|s| s.0.into()).collect();
        let ui = self.ui();
        ui.set_doc_suggestions(fresh(ui.get_doc_suggestions(), l));
    }
    pub(super) fn take_suggestion(self: &Rc<Self>, at: usize) {
        let (Shown::Doc(id), Some((_, field, v))) =
            (self.shown.get(), self.suggestions().into_iter().nth(at))
        else {
            return;
        };
        if field == "new_correspondent" {
            let (e, name) = (self.engine.clone(), v.as_str().unwrap_or("").to_string());
            // the button is to be gone at once: a second tap would make it twice
            if let Some(v) = &mut *self.suggested.borrow_mut() {
                v["new_correspondent"] = Value::Null;
            }
            self.show_suggestions();
            std::thread::spawn(wrap(
                move || e.create("correspondents", &name).map(|who| (who, name)),
                move |c, r| match r {
                    Ok((who, name)) => {
                        let new = plain_entity(who, &name);
                        Arc::make_mut(&mut *c.names.borrow_mut()).add("correspondents", new);
                        let set = Map::from_iter([("correspondent".to_string(), who.into())]);
                        c.with_store(move |s| s.edit_fields(id, set), |c, r| c.after_edit(r));
                    }
                    Err(e) => c.toast(&e.to_string()),
                },
            ));
            return;
        }
        self.with_store(
            move |s| {
                if field == "tag" {
                    let mut tags = s.detail(id)?.context("This document is gone.")?.doc.tags;
                    tags.extend(v.as_i64());
                    return s.edit_tags(id, &tags);
                }
                s.edit_fields(id, Map::from_iter([(field.to_string(), v)]))
            },
            |c, r| c.after_edit(r),
        );
    }

    pub(super) fn remove_note(self: &Rc<Self>, note: i64) {
        let Shown::Doc(id) = self.shown.get() else {
            return;
        };
        self.ask("Delete this note?", "", "Delete", true, move |c| {
            let e = c.engine.clone();
            c.ask_server(
                move |c| {
                    c.call(
                        "DELETE",
                        &format!("/api/documents/{id}/notes/?id={note}"),
                        None,
                    )?;
                    e.pull_doc(c, id)
                },
                move |c, _| {
                    c.load_detail(id);
                    c.refresh();
                },
            );
        });
    }

    // ---- cutting pages to the paper ----

    fn look_for_proposal(self: &Rc<Self>, id: i64) {
        let e = self.engine.clone();
        std::thread::spawn(wrap(
            move || e.ask_home(|c| c.get(&format!("/api/documents/{id}/crops/"), &[])),
            move |c, r| {
                let (Ok(v), true) = (r, c.shown.get() == Shown::Doc(id)) else {
                    return;
                };
                let l = proposed(&v);
                *c.proposal.borrow_mut() = l.iter().filter_map(|p| p["page"].as_i64()).collect();
                c.show_proposal();
            },
        ));
    }
    /// The answer may come before or after what the phone knows of the document.
    pub(super) fn show_proposal(&self) {
        let may = self.shown_doc().is_some_and(|d| d.can_change);
        let l = self.proposal.borrow();
        self.ui().set_doc_proposal(match (&l[..], may) {
            ([], _) | (_, false) => "".into(),
            ([p], _) => format!("Page {p} does not seem to fit the paper.").into(),
            (l, _) => format!("{} pages do not seem to fit the paper.", l.len()).into(),
        });
    }

    /// Asks about the pages that do not seem to fit, one after the other.
    pub(super) fn open_proposal(self: &Rc<Self>) {
        let Some(d) = self.shown_doc() else { return };
        let (id, before) = (d.doc.id, s(&d.raw, "modified").to_string());
        self.open_board(
            Board::new("Proposed cut")
                .load(move |c| c.get(&format!("/api/documents/{id}/crops/"), &[]))
                .ready(move |c, o| c.show_first_cut(o, id))
                .view(move |_, o| {
                    let l = proposed(&o.data.borrow());
                    let Some(p) = l.first() else {
                        return vec![block("", vec![note("Every page fits the paper.")])];
                    };
                    let n = &p["page"];
                    let mut cells = vec![
                        text(&format!("Page {n} does not seem to fit the paper. Cut and straighten it like this? The original file is kept.")),
                        note("Now"),
                        picture(o, &format!("now{n}"), "Page as it was sent"),
                        note("Proposed"),
                        picture(o, &format!("cut{n}"), "Page after cutting"),
                        primary("cut", &if l.len() > 1 { format!("Cut page {n}") } else { "Cut to fit".to_string() }),
                    ];
                    if l.len() > 1 {
                        cells.push(button("all", &format!("Cut all {} pages", l.len())));
                    }
                    cells.push(buttons("other", &["Adjust…", "Leave as it is"]));
                    vec![block("", cells)]
                })
                .act(move |c, o, k, v| {
                    let l = proposed(&o.data.borrow());
                    let Some(p) = l.first() else { return };
                    match (k, v) {
                        ("cut", _) => c.send_cuts(o, id, before.clone(), vec![(p["page"].clone(), p["corners"].clone())]),
                        ("all", _) => {
                            let all = l.iter().map(|p| (p["page"].clone(), p["corners"].clone())).collect();
                            c.send_cuts(o, id, before.clone(), all);
                        }
                        ("other", "0") => c.edit_cut(id, p["page"].as_i64().unwrap_or(1), &p["corners"], before.clone()),
                        ("other", _) => c.send_cuts(o, id, before.clone(), vec![(p["page"].clone(), Value::Null)]),
                        _ => {}
                    }
                }),
        );
    }

    fn show_first_cut(self: &Rc<Self>, o: &Rc<Open>, id: i64) {
        let Some(p) = proposed(&o.data.borrow()).into_iter().next() else {
            return;
        };
        let n = &p["page"];
        self.load_picture(
            o,
            &format!("now{n}"),
            image_path(id, n, None, 700, "original", false),
        );
        self.load_picture(
            o,
            &format!("cut{n}"),
            image_path(id, n, Some(&p["corners"]), 700, "original", false),
        );
    }

    /// `Null` for the corners leaves the page whole.
    fn send_cuts(self: &Rc<Self>, o: &Rc<Open>, id: i64, before: String, l: Vec<(Value, Value)>) {
        let cut = l.iter().any(|(_, k)| !k.is_null());
        let n = l.len();
        let more = proposed(&o.data.borrow()).len() > n;
        let l: Vec<Value> = (l.into_iter())
            .map(|(p, k)| json!({"page": p, "corners": k}))
            .collect();
        self.work(
            o,
            move |c| {
                c.call(
                    "POST",
                    &format!("/api/documents/{id}/crops/"),
                    Some(&json!({"pages": l})),
                )
            },
            move |c, v| {
                if v["task_id"].is_string() {
                    c.follow_doc(id, before);
                }
                if more && !cut {
                    // the next one
                    return c.reload_board();
                }
                c.proposal.borrow_mut().clear();
                c.show_proposal();
                c.close_board();
                if cut {
                    c.toast("Cut to fit. The text is read again.");
                }
            },
        );
    }

    /// Any page, by hand.
    fn open_cut(self: &Rc<Self>, id: i64, n: i64, before: String) {
        self.open_board(
            Board::new("Cut to the paper")
                .load(move |c| c.get(&format!("/api/documents/{id}/crops/"), &[]))
                .view(move |c, o| {
                    let known = rows(&o.data.borrow()["pages"]);
                    let mut l = vec![note("Set the corners of the paper, and the page becomes a rectangle. The original file is kept, so this can be taken back.")];
                    for p in 1..=n {
                        let cut = known.iter().any(|k| k["page"] == p && k["state"] == "applied");
                        let mut row = with_value(
                            c.nav("page", c.icons().get_crop(), &format!("Page {p}"), if cut { "Cut" } else { "Whole" }),
                            &p.to_string(),
                        );
                        if cut {
                            row.second = format!("Take back the cut of page {p}").into();
                        }
                        l.push(row);
                    }
                    vec![block("", l)]
                })
                .act(move |c, o, k, v| {
                    let page: i64 = v.parse().unwrap_or(1);
                    if k == "page-second" {
                        return c.send_cuts(o, id, before.clone(), vec![(page.into(), Value::Null)]);
                    }
                    let known = rows(&o.data.borrow()["pages"]);
                    let now = known.iter().find(|p| p["page"] == page).map(|p| p["corners"].clone());
                    c.edit_cut(id, page, &now.unwrap_or_default(), before.clone());
                }),
        );
    }

    /// The page with the four corners, which scans have as well.
    fn edit_cut(self: &Rc<Self>, id: i64, page: i64, corners: &Value, before: String) {
        let k: Vec<(f32, f32)> = rows(corners)
            .iter()
            .map(|p| {
                (
                    p[0].as_f64().unwrap_or(0.0) as f32,
                    p[1].as_f64().unwrap_or(0.0) as f32,
                )
            })
            .collect();
        let ui = self.ui();
        ui.set_corner_server(true);
        ui.set_corner_photo(Image::default());
        ui.set_corner_tab(0);
        ui.set_corner_number(page as i32);
        ui.set_corner_count(1);
        self.set_corners(k.try_into().unwrap_or(scan::WHOLE));
        *self.cutting.borrow_mut() = Some((id, page, before));
        ui.set_page(Page::Corners);
        self.ask_server(
            move |c| {
                c.bytes(&image_path(id, &page.into(), None, 1400, "original", false))
                    .map(|b| decode(&b))
            },
            move |c, p| match p {
                _ if c
                    .cutting
                    .borrow()
                    .as_ref()
                    .is_none_or(|k| (k.0, k.1) != (id, page)) => {}
                Some(p) => c.ui().set_corner_photo(Image::from_rgba8(p)),
                None => c.toast("This page is not a picture and cannot be cut."),
            },
        );
    }
    fn corners_now(&self) -> Option<Value> {
        let k: Vec<(f32, f32)> = self.ui().get_corners().iter().map(|c| (c.x, c.y)).collect();
        let k: scan::Corners = k.try_into().ok()?;
        scan::usable(&k).then(|| json!(k.iter().map(|p| [p.0, p.1]).collect::<Vec<_>>()))
    }
    /// The result, as the server would make it.
    pub(super) fn show_cut(self: &Rc<Self>) {
        let Some((id, page, _)) = self.cutting.borrow().clone() else {
            return;
        };
        let ui = self.ui();
        let Some(k) = self.corners_now() else {
            ui.set_corner_tab(0);
            return self
                .toast("The corners cross each other. Move them to the corners of the sheet.");
        };
        ui.set_corner_ready(false);
        let job = self.corner_job.get() + 1;
        self.corner_job.set(job);
        self.ask_server(
            move |c| {
                c.bytes(&image_path(
                    id,
                    &page.into(),
                    Some(&k),
                    1200,
                    "original",
                    false,
                ))
                .map(|b| decode(&b))
            },
            move |c, p| {
                if let Some(p) = p.filter(|_| c.corner_job.get() == job) {
                    c.ui().set_corner_result(Image::from_rgba8(p));
                    c.ui().set_corner_ready(true);
                }
            },
        );
    }
    pub(super) fn save_cut(self: &Rc<Self>) {
        let Some(k) = self.corners_now() else {
            return self
                .toast("The corners cross each other. Move them to the corners of the sheet.");
        };
        let Some((id, page, before)) = self.cutting.borrow().clone() else {
            return;
        };
        // the whole page is no cut
        let whole = k == json!([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        self.leave_cut();
        if let Some(o) = self.board() {
            self.send_cuts(
                &o,
                id,
                before,
                vec![(page.into(), if whole { Value::Null } else { k })],
            );
        }
    }
    pub(super) fn leave_cut(self: &Rc<Self>) {
        self.cutting.take();
        self.ui().set_corner_server(false);
        self.ui().set_page(Page::Panel);
    }

    // ---- cleaning up scans ----

    fn open_clean(self: &Rc<Self>, id: i64, before: String) {
        self.open_board(
            Board::new("Clean up scan")
                .ready(move |c, o| c.show_clean(o, id))
                .load(move |c| {
                    let mut v = c.get(&format!("/api/documents/{id}/looks/"), &[])?;
                    // the pages are shown cut as they are stored
                    v["crops"] = c.get(&format!("/api/documents/{id}/crops/"), &[])?["pages"].take();
                    Ok(v)
                })
                .form(|d| json!({"page": 0, "look": 3, "smooth": rows(&d["pages"]).iter().any(|p| p["smooth"] == true)}))
                .view(move |_, o| {
                    let d = o.data.borrow();
                    let l = ints(&d["pictures"]);
                    if l.is_empty() {
                        return vec![block("", vec![note("No page of this document is a picture, so there is nothing to clean up.")])];
                    }
                    let at = (o.id("page").unwrap_or(0) as usize).min(l.len() - 1);
                    let now = rows(&d["pages"]);
                    let is = now.iter().find(|p| p["page"] == l[at]);
                    let look = is.map_or("original", |p| s(p, "look"));
                    let mut name = LOOKS.iter().find(|k| k.0 == look).map_or(look, |k| k.1).to_string();
                    if is.is_some_and(|p| p["smooth"] == true) {
                        name += ", smoothed";
                    }
                    let mut c = vec![note("Takes away shadows, folds and the tint of the paper and makes the writing dark and sharp. The original file is kept, so this can be undone.")];
                    if l.len() > 1 {
                        c.push(note(&format!("Page {}, {} of {} scanned pages.", l[at], at + 1, l.len())));
                        c.push(buttons("step", &["Previous page", "Next page"]));
                    }
                    c.push(fact("It is now", &name));
                    for (i, (_, t)) in LOOKS.iter().enumerate() {
                        c.push(with_value(crate::Cell { kind: CellKind::Choice, key: "look".into(), text: (*t).into(), on: o.id("look") == Some(i as i64), ..Default::default() }, &i.to_string()));
                    }
                    c.push(switch("smooth", "Smooth out creases and folds", "For paper that was folded or crumpled: bent edges and lines become straight again.", o.on("smooth")));
                    c.push(picture(o, &clean_key(o, &l), "The page"));
                    c.push(primary("all", if l.len() > 1 { "Apply to all pages" } else { "Apply" }));
                    if l.len() > 1 {
                        c.push(button("one", "Only this page"));
                    }
                    if !now.is_empty() {
                        c.push(button("undo", "Undo the clean-up"));
                    }
                    vec![block("", c)]
                })
                .act(move |c, o, k, v| {
                    let l = ints(&o.data.borrow()["pictures"]);
                    let at = o.id("page").unwrap_or(0);
                    let look = LOOKS[(o.id("look").unwrap_or(3) as usize).min(3)].0;
                    let send = |look: &'static str, page: Option<i64>| {
                        let before = before.clone();
                        // a page as it was sent keeps its creases, too
                        let mut b = json!({"look": look, "smooth": o.on("smooth") && look != "original"});
                        if let Some(p) = page {
                            b["pages"] = json!([p]);
                        }
                        c.work(o, move |c| c.call("POST", &format!("/api/documents/{id}/looks/"), Some(&b)), move |c, v| {
                            if v["task_id"].is_null() {
                                return c.toast("It looks like that already.");
                            }
                            c.follow_doc(id, before);
                            c.close_board();
                            c.toast(if look == "original" { "The pages as they were sent are coming back." } else { "Cleaning up. The text is read again." });
                        });
                    };
                    match k {
                        "step" => {
                            let to = at + if v == "0" { -1 } else { 1 };
                            o.put("page", to.clamp(0, l.len() as i64 - 1));
                            c.show_clean(o, id);
                            c.draw_board();
                        }
                        "set:look" | "set:smooth" => c.show_clean(o, id),
                        "all" => send(look, None),
                        "one" => send(look, l.get(at as usize).copied()),
                        "undo" => send("original", None),
                        _ => {}
                    }
                }),
        );
    }
    fn show_clean(self: &Rc<Self>, o: &Rc<Open>, id: i64) {
        let (l, crops) = {
            let d = o.data.borrow();
            (ints(&d["pictures"]), rows(&d["crops"]))
        };
        let Some(page) = l.get(o.id("page").unwrap_or(0) as usize) else {
            return;
        };
        let key = clean_key(o, &l);
        if o.pictures.borrow().contains_key(&key) {
            return;
        }
        let cut = crops
            .iter()
            .find(|p| p["page"] == *page && p["state"] == "applied");
        let look = LOOKS[(o.id("look").unwrap_or(3) as usize).min(3)].0;
        let path = image_path(
            id,
            &(*page).into(),
            cut.map(|p| &p["corners"]),
            1200,
            look,
            o.on("smooth"),
        );
        self.load_picture(o, &key, path);
    }

    // ---- who may see it ----

    /// One document: shows and replaces its permissions. Several: adds to what each of them has.
    pub(super) fn open_permissions(self: &Rc<Self>, ids: Vec<i64>) {
        let one = (ids.len() == 1).then(|| ids[0]);
        let users = self.can("view_user") || self.account()["user"]["is_staff"] == true;
        let title = match one {
            Some(_) => "Permissions".to_string(),
            None => format!("Permissions of {} documents", ids.len()),
        };
        self.open_board(
            Board::new(&title)
                .load(move |c| {
                    let all = || [("page_size", "1000".to_string())];
                    let mut v = json!({"groups": rows(&c.get("/api/groups/", &all())?)});
                    if users {
                        v["users"] = rows(&c.get("/api/users/", &all())?).into();
                    }
                    if let Some(id) = one {
                        let d = c.get(&format!("/api/documents/{id}/"), &[("full_perms", "true".into())])?;
                        v["owner"] = d["owner"].clone();
                        v["permissions"] = d["permissions"].clone();
                    }
                    Ok(v)
                })
                .form(move |v| {
                    let mut f = json!({"owner": v["owner"], "keep": one.is_none()});
                    for (kind, key) in [("users", "u"), ("groups", "g")] {
                        for x in rows(&v[kind]) {
                            let id = x["id"].as_i64().unwrap_or(0);
                            let has = |p: &str| ints(&v["permissions"][p][kind]).contains(&id);
                            f[format!("{key}{id}")] = if has("change") { 2 } else if has("view") { 1 } else { 0 }.into();
                        }
                    }
                    f
                })
                .view(move |c, o| {
                    let d = o.data.borrow();
                    let people = rows(&d["users"]);
                    let mut out = vec![block("", vec![note(if one.is_some() {
                        "The owner and superusers always have access. A document without an owner is open to everyone."
                    } else {
                        "Access chosen here is added to what each document already has."
                    })])];
                    if users {
                        let owner = o.id("owner");
                        let name = match owner {
                            _ if o.on("keep") => "Unchanged".to_string(),
                            None => "Nobody (open to everyone)".into(),
                            Some(id) => people.iter().find(|u| u["id"] == id).map_or(format!("#{id}"), |u| s(u, "username").into()),
                        };
                        out.push(block("Owner", vec![c.choose("owner", "Owner", &name, false)]));
                    }
                    let words = if one.is_some() { LEVELS } else { ["Unchanged", LEVELS[1], LEVELS[2]] };
                    let short = [words[0], "View", "Change"];
                    let mut l = vec![];
                    for g in rows(&d["groups"]) {
                        let k = format!("g{}", g["id"]);
                        l.push(segments(&k, &format!("{} (group)", s(&g, "name")), &short, o.id(&k).unwrap_or(0) as usize));
                    }
                    for u in people.iter().filter(|u| u["is_superuser"] != true && u["id"].as_i64() != o.id("owner")) {
                        let k = format!("u{}", u["id"]);
                        l.push(segments(&k, s(u, "username"), &short, o.id(&k).unwrap_or(0) as usize));
                    }
                    if l.is_empty() {
                        l.push(note("There are no groups or other users to share with."));
                    }
                    out.push(block("Access", l));
                    out
                })
                .save("Save")
                .act(move |c, o, k, _| match k {
                    "owner" => {
                        let mut all = vec![];
                        if one.is_none() {
                            all.push(plain_entity(-1, "Unchanged"));
                        }
                        all.push(plain_entity(0, "Nobody (open to everyone)"));
                        for u in rows(&o.data.borrow()["users"]) {
                            all.push(plain_entity(u["id"].as_i64().unwrap_or(0), s(&u, "username")));
                        }
                        let now = if o.on("keep") { -1 } else { o.id("owner").unwrap_or(0) };
                        let o = o.clone();
                        c.choose_from("Owner", all, vec![now], false, move |c, l| {
                            let id = l.first().copied().unwrap_or(0);
                            o.put("keep", id == -1);
                            o.put("owner", if id > 0 { json!(id) } else { Value::Null });
                            c.draw_board();
                        });
                    }
                    "save" => {
                        let level = |key: &str, kind: &str, least: i64| -> Vec<i64> {
                            rows(&o.data.borrow()[kind])
                                .iter()
                                .filter_map(|x| x["id"].as_i64())
                                .filter(|id| o.id(&format!("{key}{id}")).unwrap_or(0) >= least)
                                .collect()
                        };
                        let mut perms = json!({"view": {"users": level("u", "users", 1), "groups": level("g", "groups", 1)},
                            "change": {"users": level("u", "users", 2), "groups": level("g", "groups", 2)}});
                        // who the account cannot see keeps what they have
                        if one.is_some() && !users {
                            for p in ["view", "change"] {
                                perms[p]["users"] = o.data.borrow()["permissions"][p]["users"].clone();
                            }
                        }
                        let (keep, owner, ids) = (o.on("keep") || !users, o.get("owner"), ids.clone());
                        c.work(
                            o,
                            move |c| {
                                let mut b = json!({"set_permissions": perms});
                                if !keep {
                                    b["owner"] = owner;
                                }
                                match one {
                                    Some(id) => c.call("PATCH", &format!("/api/documents/{id}/"), Some(&b)),
                                    None => {
                                        b["merge"] = true.into();
                                        c.call("POST", "/api/documents/bulk_edit/", Some(&json!({"documents": ids, "method": "set_permissions", "parameters": b})))
                                    }
                                }
                            },
                            |c, _| {
                                c.close_board();
                                c.toast("Permissions saved.");
                                c.sync(false);
                            },
                        );
                    }
                    _ => {}
                }),
        );
    }

    // ---- several documents at once ----

    pub(super) fn tick(&self, id: i64) {
        let mut l = self.ticked.borrow_mut();
        match l.iter().position(|d| *d == id) {
            Some(i) => {
                l.remove(i);
            }
            None => l.push(id),
        }
        drop(l);
        self.show_ticked();
    }
    pub(super) fn show_ticked(&self) {
        let l = self.ticked.borrow();
        self.docs.tick(&l);
        self.ui().set_ticked(l.len() as i32);
    }
    pub(super) fn tick_all(&self) {
        let all = self.docs.ids();
        let same = self.ticked.borrow().len() == all.len();
        *self.ticked.borrow_mut() = if same { vec![] } else { all };
        self.show_ticked();
    }
    pub(super) fn stop_ticking(&self) {
        self.ticked.borrow_mut().clear();
        self.ui().set_ticking(false);
        self.show_ticked();
    }

    /// Back to the list, where nothing is ticked any more; returns what was.
    fn done_ticking(self: &Rc<Self>) -> Vec<i64> {
        let ids = self.ticked.borrow().clone();
        self.close_boards();
        self.stop_ticking();
        self.ui().set_page(Page::Documents);
        ids
    }

    /// Change each of the ticked documents on the phone; it is sent like any other change, also later.
    fn change_ticked(self: &Rc<Self>, f: impl Fn(&mut Store, i64) -> Result<()> + Send + 'static) {
        let ids = self.done_ticking();
        self.with_store(
            move |s| {
                for id in ids {
                    f(s, id)?;
                }
                Ok(())
            },
            |c, r| c.after_edit(r),
        );
    }

    pub(super) fn open_bulk(self: &Rc<Self>) {
        let ids = self.ticked.borrow().clone();
        if ids.is_empty() {
            return;
        }
        let n = ids.len();
        self.open_board(
            Board::new(&count(n, "document"))
                .view(move |c, _| {
                    let i = c.icons();
                    let mut out = vec![];
                    if c.can("change_document") {
                        let mut l = vec![
                            c.nav(
                                "fill",
                                i.get_sync(),
                                "Fill in what is missing",
                                "Correspondent, type, storage path and tags, where nothing was chosen yet. Corrects a date that is a birthday",
                            ),
                            c.nav("add-tags", i.get_label(), "Add tags", ""),
                            c.nav("remove-tags", i.get_label(), "Remove tags", ""),
                            c.nav("correspondents", i.get_person(), "Set correspondent", ""),
                            c.nav("document_types", i.get_doc(), "Set document type", ""),
                            c.nav("storage_paths", i.get_folder(), "Set storage path", ""),
                            c.nav("field", i.get_edit(), "Set or remove a custom field", ""),
                        ];
                        l.push(note("All but the first work without a connection, too."));
                        out.push(block("Labels", l));
                        let mut l = vec![];
                        if n > 1 && c.can("add_document") {
                            l.push(c.nav("merge", i.get_note(), "Merge", "One new PDF of all of them"));
                        }
                        l.push(c.nav("clean", i.get_image(), "Clean up scans", "White paper, dark writing, no shadows"));
                        l.push(c.nav("again", i.get_sync(), "Read text again", "Replaces the text stored now"));
                        l.push(c.nav("permissions", i.get_lock(), "Permissions", "Who may see and change them"));
                        out.push(block("Files", l));
                    }
                    let mut l = vec![c.nav("zip", i.get_folder(), "Save as ZIP", "Into a folder of this phone")];
                    if c.can("delete_document") {
                        l.push(danger("delete", "Move to trash"));
                    }
                    out.push(block("", l));
                    out
                })
                .act(move |c, o, k, _| {
                    let ids = ids.clone();
                    match k {
                        "fill" => {
                            let b = json!({"documents": ids, "method": "fill_in", "parameters": {}});
                            c.work(o, move |c| c.call("POST", "/api/documents/bulk_edit/", Some(&b)), |c, v| {
                                let n = rows(&v["affected_documents"]).len();
                                c.done_with_ticked(&if n == 0 {
                                    "Nothing found that is missing.".to_string()
                                } else {
                                    format!("{} got something new.", count(n, "document"))
                                });
                            });
                        }
                        "add-tags" | "remove-tags" => {
                            let add = k == "add-tags";
                            c.choose_from(if add { "Add tags" } else { "Remove tags" }, c.kind("tags"), vec![], true, move |c, tags| {
                                if tags.is_empty() {
                                    return;
                                }
                                c.change_ticked(move |s, id| {
                                    let Some(d) = s.detail(id)? else { return Ok(()) };
                                    let mut now = d.doc.tags;
                                    if add {
                                        now.extend(&tags);
                                    } else {
                                        now.retain(|t| !tags.contains(t));
                                    }
                                    s.edit_tags(id, &now)
                                });
                            });
                        }
                        "correspondents" | "document_types" | "storage_paths" => {
                            let Some(kind) = KINDS.iter().find(|x| x.0 == k) else { return };
                            let field = ["correspondent", "document_type", "storage_path"][["correspondents", "document_types", "storage_paths"].iter().position(|x| *x == k).unwrap_or(0)];
                            let mut all = c.kind(kind.0);
                            all.insert(0, plain_entity(0, "None"));
                            c.choose_from(&format!("Set {}", kind.2), all, vec![], false, move |c, l| {
                                let v = l.first().filter(|id| **id > 0).map_or(Value::Null, |id| (*id).into());
                                c.change_ticked(move |s, id| s.edit_fields(id, Map::from_iter([(field.to_string(), v.clone())])));
                            });
                        }
                        "field" => c.open_bulk_field(),
                        "merge" => c.open_merge(ids),
                        "clean" => {
                            // each look, and each but the page as it was sent without creases
                            let all: Vec<(&str, String, bool)> = (LOOKS.iter().map(|l| (l.0, l.1.to_string(), false)))
                                .chain(LOOKS[1..].iter().map(|l| (l.0, format!("{}, creases smoothed out", l.1), true)))
                                .collect();
                            let names: Vec<&str> = all.iter().map(|l| l.1.as_str()).collect();
                            let ways: Vec<(&str, bool)> = all.iter().map(|l| (l.0, l.2)).collect();
                            let o = o.clone();
                            c.choose_word("Clean up scans", &names, 3, move |c, i| {
                                let b = json!({"documents": ids, "method": "clean_up", "parameters": {"look": ways[i].0, "smooth": ways[i].1}});
                                c.work(&o, move |c| c.call("POST", "/api/documents/bulk_edit/", Some(&b)), move |c, v| {
                                    let n = rows(&v["affected_documents"]).len();
                                    c.done_with_ticked(&if n == 0 {
                                        "They look like that already.".to_string()
                                    } else {
                                        format!("{} changed by the server.", if n == 1 { "1 document is being".into() } else { format!("{n} documents are being") })
                                    });
                                });
                            });
                        }
                        "again" => {
                            let o = o.clone();
                            c.ask("Read their text again?", "The text stored now is replaced.", "Read again", false, move |c| {
                                let b = json!({"documents": ids});
                                c.work(&o, move |c| c.call("POST", "/api/documents/reprocess/", Some(&b)), |c, _| c.done_with_ticked("The server reads their text again."));
                            });
                        }
                        "permissions" => c.open_permissions(ids),
                        "zip" => {
                            let b = json!({"documents": ids, "content": "archive", "compression": "deflated"});
                            c.save_from_server("/api/documents/bulk_download/".into(), Some(b), "documents.zip");
                        }
                        "delete" => c.ask(&format!("Move {} to the trash?", count(n, "document")), "They can be brought back from there.", "Move to trash", true, |c| {
                            let ids = c.done_ticking();
                            c.move_to_trash(ids);
                        }),
                        _ => {}
                    }
                }),
        );
    }

    fn done_with_ticked(self: &Rc<Self>, what: &str) {
        if !self.boards.late.get() {
            self.close_boards();
            self.stop_ticking();
            self.go(Page::Documents);
        }
        self.toast(what);
        self.sync_often();
    }

    /// The server goes on for a while after its answer: look a few times what became of it.
    pub(super) fn sync_often(self: &Rc<Self>) {
        for s in [3, 10, 30, 90] {
            let w = Rc::downgrade(self);
            Timer::single_shot(Duration::from_secs(s), move || {
                if let Some(c) = w.upgrade() {
                    c.sync(false);
                }
            });
        }
    }

    fn open_merge(self: &Rc<Self>, ids: Vec<i64>) {
        let names: Vec<(i64, String)> = (ids.iter())
            .filter_map(|id| Some((*id, self.docs.find(*id)?.title)))
            .collect();
        self.open_board(
            Board::new("Merge documents")
                .form(move |_| json!({"order": names.iter().map(|n| n.0).collect::<Vec<_>>(), "names": names.iter().map(|n| n.1.clone()).collect::<Vec<_>>(), "trash": false}))
                .view(|c, o| {
                    let mut l = vec![note("Creates one new PDF in this order. It takes its tags and details from the first document. Tap one to move it up.")];
                    for (i, n) in rows(&o.get("names")).iter().enumerate() {
                        l.push(with_value(c.nav("up", c.icons().get_up(), &format!("{}. {}", i + 1, n.as_str().unwrap_or("")), ""), &i.to_string()));
                    }
                    if c.can("delete_document") {
                        l.push(toggle(o, "trash", "Move the originals to the trash", ""));
                    }
                    l.push(primary("merge", "Merge"));
                    vec![block("", l)]
                })
                .act(|c, o, k, v| match k {
                    "up" => {
                        let i: usize = v.parse().unwrap_or(0);
                        if i > 0 {
                            for key in ["order", "names"] {
                                let mut l = rows(&o.get(key));
                                l.swap(i - 1, i);
                                o.put(key, l);
                            }
                            c.draw_board();
                        }
                    }
                    "merge" => {
                        let b = json!({"documents": o.get("order"), "delete_originals": o.on("trash")});
                        c.work(o, move |c| c.call("POST", "/api/documents/merge/", Some(&b)), |c, _| c.done_with_ticked("The merged document appears once the server has processed it."));
                    }
                    _ => {}
                }),
        );
    }

    fn open_bulk_field(self: &Rc<Self>) {
        self.open_field_value(
            "Custom field",
            &["Set value", "Remove field"],
            json!({}),
            |_| vec![("exact", "", true)],
            |c, id, _, v, which| {
                c.change_ticked(move |s, doc| {
                    let Some(d) = s.detail(doc)? else {
                        return Ok(());
                    };
                    let mut l = rows(&d.raw["custom_fields"]);
                    l.retain(|f| f["field"] != id);
                    if which == 0 {
                        l.push(json!({"field": id, "value": v}));
                    }
                    s.edit_fields(
                        doc,
                        Map::from_iter([("custom_fields".to_string(), l.into())]),
                    )
                })
            },
        );
    }

    pub(super) fn open_filter_field(self: &Rc<Self>) {
        let now = match &self.filter.borrow().field {
            Some((id, op, v)) => {
                let missing = op == "exists" && *v == json!(false);
                json!({"field": id, "op": if missing { "missing" } else { op }, "value": typed_text(v)})
            }
            None => json!({}),
        };
        self.open_field_value(
            "Custom field",
            &["Apply"],
            now,
            conditions,
            |c, id, op, v, _| {
                let f = match op {
                    "missing" => (id, "exists".to_string(), json!(false)),
                    "exists" => (id, "exists".into(), json!(true)),
                    op => (id, op.to_string(), v),
                };
                c.close_board();
                c.change_filter(|x| x.field = Some(f));
                c.ui().set_sheet(Sheet::Filter);
            },
        );
    }

    /// Choose a custom field, perhaps a condition, and a value.
    fn open_field_value(
        self: &Rc<Self>,
        title: &str,
        does: &'static [&'static str],
        now: Value,
        ops: fn(&str) -> Vec<(&'static str, &'static str, bool)>,
        done: impl Fn(&Rc<Ctl>, i64, &'static str, Value, usize) + 'static,
    ) {
        let fields = self.raw("custom_fields");
        if fields.is_empty() {
            return self.toast("There are no custom fields. Make one under Settings, Manage.");
        }
        let all = fields.clone();
        let first = fields[0].0;
        let find = move |o: &Open| {
            let id = o.id("field").unwrap_or(0);
            all.iter()
                .find(|f| f.0 == id)
                .map_or(Value::Null, |f| f.1.clone())
        };
        let find2 = find.clone();
        self.open_board(
            Board::new(title)
                .form(move |_| {
                    json!({"field": now["field"].as_i64().unwrap_or(first), "op": s(&now, "op"), "value": s(&now, "value")})
                })
                .view(move |c, o| {
                    let f = find(o);
                    let kind = s(&f, "data_type");
                    let l = ops(kind);
                    let op = l.iter().find(|x| x.0 == o.text("op")).unwrap_or(&l[0]);
                    let mut cells = vec![c.choose("field", "Field", s(&f, "name"), false)];
                    if l.len() > 1 {
                        cells.push(c.choose("op", "Condition", op.1, false));
                    }
                    if op.2 {
                        cells.push(c.field_cell("value", &f, &o.text("value"), "Value", l.len() > 1));
                    }
                    cells.push(primary("0", does[0]));
                    if let Some(t) = does.get(1) {
                        cells.push(danger("1", t));
                    }
                    vec![block("", cells)]
                })
                .act(move |c, o, k, _| {
                    let f = find2(o);
                    let kind = s(&f, "data_type").to_string();
                    let l = ops(&kind);
                    match k {
                        "field" => {
                            let all = fields.iter().map(|(id, f)| plain_entity(*id, s(f, "name"))).collect();
                            let chosen = o.id("field").into_iter().collect();
                            let o = o.clone();
                            c.choose_from("Field", all, chosen, false, move |c, l| {
                                if let Some(id) = l.first() {
                                    o.put("field", *id);
                                    o.put("op", "");
                                    o.put("value", "");
                                }
                                c.draw_board();
                            });
                        }
                        "op" => {
                            let names: Vec<&str> = l.iter().map(|x| x.1).collect();
                            let at = l.iter().position(|x| x.0 == o.text("op")).unwrap_or(0);
                            let (o, l) = (o.clone(), l.clone());
                            c.choose_word("Condition", &names, at, move |c, i| {
                                o.put("op", l[i].0);
                                c.draw_board();
                            });
                        }
                        "value" => {
                            let o = o.clone();
                            c.choose_value(&f, &o.text("value"), move |c, v| {
                                o.put("value", v);
                                c.draw_board();
                            });
                        }
                        "0" | "1" => {
                            let which = usize::from(k == "1");
                            let op = *l.iter().find(|x| x.0 == o.text("op")).unwrap_or(&l[0]);
                            let v = match kind.as_str() {
                                "boolean" => Ok(json!(o.text("value") == "true")),
                                _ => typed_value(&kind, &o.text("value")),
                            };
                            let v = match v {
                                Ok(Value::Null) if op.2 && which == 0 && l.len() > 1 => return c.complain(o, "Enter a value."),
                                Ok(v) => v,
                                Err(e) => return c.complain(o, &format!("The value {e}.")),
                            };
                            done(c, o.id("field").unwrap_or(0), op.0, v, which);
                        }
                        _ => {}
                    }
                }),
        );
    }

    /// The control for one value of a custom field. `search`: part of a text will do.
    fn field_cell(&self, key: &str, f: &Value, now: &str, label: &str, search: bool) -> Cell {
        let base = |kind: CellKind| Cell {
            kind,
            key: key.into(),
            text: label.into(),
            value: now.into(),
            ..Default::default()
        };
        match s(f, "data_type") {
            "boolean" => switch(key, label, "", now == "true"),
            "select" => {
                let shown = options(f)
                    .into_iter()
                    .find(|o| typed_text(&o.0) == now)
                    .map_or(String::new(), |o| o.1);
                self.choose(key, label, &shown, true)
            }
            "date" => Cell {
                icon: self.icons().get_calendar(),
                ..self.choose(key, label, &util::nice_date(now), true)
            },
            "integer" => Cell {
                at: 1,
                on: true,
                ..base(CellKind::Field)
            },
            "float" => Cell {
                at: 2,
                on: true,
                ..base(CellKind::Field)
            },
            "longtext" if !search => Cell {
                at: 3,
                ..base(CellKind::Area)
            },
            "monetary" => {
                let m = s(&f["extra_data"], "default_currency");
                let m = if m.is_empty() { "EUR" } else { m };
                Cell {
                    on: true,
                    options: strings(&[&format!("{m}12.50")]),
                    ..base(CellKind::Field)
                }
            }
            "documentlink" => Cell {
                on: true,
                hint: "Numbers of documents, with commas between them".into(),
                ..base(CellKind::Field)
            },
            "url" => Cell {
                on: true,
                ..base(CellKind::Field)
            },
            _ => base(CellKind::Field),
        }
    }

    /// Choose the value of a field that has a list or a calendar; `done` gets it as text.
    fn choose_value(
        self: &Rc<Self>,
        f: &Value,
        now: &str,
        done: impl FnOnce(&Rc<Ctl>, String) + 'static,
    ) {
        if s(f, "data_type") == "date" {
            *self.day_for.borrow_mut() = Some((now.to_string(), Box::new(done)));
            return self.open_calendar("panel");
        }
        let l = options(f);
        let at = l.iter().position(|o| typed_text(&o.0) == now);
        let all = l
            .iter()
            .enumerate()
            .map(|(i, o)| plain_entity(i as i64 + 1, &o.1))
            .collect();
        let chosen = at.map(|i| i as i64 + 1).into_iter().collect();
        self.choose_from(s(f, "name"), all, chosen, false, move |c, chosen| {
            if let Some((v, _)) = chosen.first().and_then(|i| l.get(*i as usize - 1)) {
                done(c, typed_text(v));
            }
        });
    }

    pub(super) fn filter_field_name(&self) -> String {
        let f = self.filter.borrow();
        let Some((id, op, v)) = &f.field else {
            return "Any".into();
        };
        let raw = self.raw_one("custom_fields", *id).unwrap_or_default();
        let name = match s(&raw, "name") {
            "" => format!("Field #{id}"),
            n => n.to_string(),
        };
        if op == "exists" {
            let not = if *v == json!(false) { "not " } else { "" };
            return format!("{name} is {not}on the document");
        }
        let l = conditions(s(&raw, "data_type"));
        let how = l.iter().find(|c| c.0 == op).map_or(op.as_str(), |c| c.1);
        format!("{name} {how} {}", field_text(&raw, v))
    }

    // ---- more fields on the page for editing ----

    /// The archive serial number, the storage path and the custom fields.
    pub(super) fn show_edit_more(&self) {
        let e = self.edit.borrow();
        let mut l = vec![self.choose(
            "edit-storage",
            "Storage path",
            &self.name("storage_paths", e.1.storage_path, ""),
            true,
        )];
        l.push(Cell {
            at: 1,
            on: true,
            kind: CellKind::Field,
            key: "edit-asn".into(),
            text: "Archive serial number".into(),
            value: e.1.asn.as_str().into(),
            ..Default::default()
        });
        if e.1.asn.trim().is_empty() {
            l.push(button("edit-next-asn", "Next free serial number"));
        }
        let defs = self.raw("custom_fields");
        for (id, v) in &e.1.fields {
            let f = defs
                .iter()
                .find(|d| d.0 == *id)
                .map_or(Value::Null, |d| d.1.clone());
            let name = match s(&f, "name") {
                "" => format!("Field #{id}"),
                n => n.to_string(),
            };
            l.push(self.field_cell(&format!("edit-cf{id}"), &f, v, &name, false));
        }
        let left = defs.iter().any(|d| !e.1.fields.iter().any(|f| f.0 == d.0));
        if left {
            l.push(button("edit-add", "Add a custom field"));
        }
        if !e.1.fields.is_empty() {
            l.push(button("edit-remove", "Remove a custom field"));
        }
        self.app.global::<Panel>().set_edit(model(l));
    }
    pub(super) fn edit_typed(&self, k: &str, v: &str) {
        let e = &mut self.edit.borrow_mut().1;
        if k == "asn" {
            e.asn = v.into();
        } else if let Some(f) = field_of(k).and_then(|id| e.fields.iter_mut().find(|f| f.0 == id)) {
            f.1 = v.into();
        }
    }
    pub(super) fn edit_set(&self, k: &str, v: &str) {
        if k == "storage" {
            self.edit.borrow_mut().1.storage_path = None;
        } else if let Some(id) = field_of(k) {
            let yes_no = (self.raw_one("custom_fields", id))
                .is_some_and(|f| s(&f, "data_type") == "boolean");
            let v = match (yes_no, v) {
                (true, "1") => "true",
                (true, _) => "false",
                (_, v) => v,
            };
            self.edit_typed(k, v);
        }
        self.show_edit_more();
    }
    pub(super) fn edit_act(self: &Rc<Self>, k: &str) {
        let defs = self.raw("custom_fields");
        let have: Vec<i64> = self.edit.borrow().1.fields.iter().map(|f| f.0).collect();
        match k {
            "storage" => {
                let mut all = self.kind("storage_paths");
                all.insert(0, plain_entity(0, "None"));
                let now = vec![self.edit.borrow().1.storage_path.unwrap_or(0)];
                self.choose_from("Storage path", all, now, false, |c, l| {
                    c.edit.borrow_mut().1.storage_path = l.first().copied().filter(|i| *i > 0);
                    c.show_edit_more();
                });
            }
            "next-asn" => self.ask_server(
                |c| c.get("/api/documents/next_asn/", &[]),
                |c, v| {
                    c.edit.borrow_mut().1.asn = v.to_string();
                    c.show_edit_more();
                },
            ),
            "add" => {
                let all = (defs.iter())
                    .filter(|d| !have.contains(&d.0))
                    .map(|d| plain_entity(d.0, s(&d.1, "name")))
                    .collect();
                self.choose_from("Add a custom field", all, vec![], false, move |c, l| {
                    if let Some(id) = l.first() {
                        let yes_no = defs
                            .iter()
                            .any(|d| d.0 == *id && s(&d.1, "data_type") == "boolean");
                        c.edit.borrow_mut().1.fields.push((
                            *id,
                            if yes_no {
                                "false".into()
                            } else {
                                String::new()
                            },
                        ));
                    }
                    c.show_edit_more();
                });
            }
            "remove" => {
                let all = (defs.iter())
                    .filter(|d| have.contains(&d.0))
                    .map(|d| plain_entity(d.0, s(&d.1, "name")))
                    .collect();
                self.choose_from("Remove a custom field", all, vec![], false, |c, l| {
                    c.edit.borrow_mut().1.fields.retain(|f| !l.contains(&f.0));
                    c.show_edit_more();
                });
            }
            k => {
                let Some(f) = field_of(k).and_then(|id| defs.iter().find(|d| d.0 == id).cloned())
                else {
                    return;
                };
                let (id, k) = (f.0, k.to_string());
                let now = (self.edit.borrow().1.fields.iter())
                    .find(|x| x.0 == id)
                    .map_or(String::new(), |x| x.1.clone());
                self.choose_value(&f.1, &now, move |c, v| {
                    c.edit_typed(&k, &v);
                    c.show_edit_more();
                });
            }
        }
    }

    /// The custom fields as they stand on the page, for the server; an error names the field.
    pub(super) fn edited_fields(&self, l: &[(i64, String)]) -> std::result::Result<Value, String> {
        let defs = self.raw("custom_fields");
        let mut out = vec![];
        for (id, t) in l {
            let f = defs
                .iter()
                .find(|d| d.0 == *id)
                .map_or(Value::Null, |d| d.1.clone());
            let v = match s(&f, "data_type") {
                "boolean" => json!(t == "true"),
                // the id of an option may be a number in archives of other servers
                "select" => options(&f)
                    .into_iter()
                    .find(|o| typed_text(&o.0) == *t)
                    .map_or(Value::Null, |o| o.0),
                kind => typed_value(kind, t).map_err(|e| format!("“{}” {e}.", s(&f, "name")))?,
            };
            out.push(json!({"field": id, "value": v}));
        }
        Ok(out.into())
    }

    // ---- searching ----

    /// Words are looked for on the phone. What means more than that the server has to find; without a connection
    /// its words have to do.
    pub(super) fn search_server(self: &Rc<Self>) {
        let q = self.filter.borrow().text.clone();
        if !views::has_operators(&q) || self.phone.network().is_none() {
            return;
        }
        let e = self.engine.clone();
        let ask = q.clone();
        std::thread::spawn(wrap(
            move || e.find(&[("query".into(), ask), ("ordering".into(), "-score".into())]),
            move |c, r| {
                if c.filter.borrow().text != q {
                    return;
                }
                match r {
                    Ok(ids) => {
                        c.filter.borrow_mut().found = Some((q, ids));
                        c.refresh();
                    }
                    Err(NetError::Offline(_)) => {}
                    Err(e) => c.toast(&e.to_string()),
                }
            },
        ));
    }

    /// Offer how the word being typed may go on.
    pub(super) fn show_words(self: &Rc<Self>) {
        let q = self.ui().get_query().to_string();
        let start = q
            .rsplit(|c: char| !c.is_alphanumeric())
            .next()
            .unwrap_or("")
            .to_string();
        if start.chars().count() < 2 {
            return self.ui().set_words(Default::default());
        }
        self.ask_store(
            move |s| {
                let l = s.complete(&start)?;
                Ok((
                    l.into_iter()
                        .filter(|w| names::fold(w) != names::fold(&start))
                        .collect::<Vec<_>>(),
                    start,
                ))
            },
            move |c, r| {
                if let Ok((l, _)) = r
                    && c.ui().get_query() == q.as_str()
                {
                    c.ui()
                        .set_words(model(l.iter().map(|w| w.as_str().into()).collect()));
                }
            },
        );
    }
    pub(super) fn complete(self: &Rc<Self>, word: &str) {
        let ui = self.ui();
        let q = ui.get_query().to_string();
        let keep = q.trim_end_matches(char::is_alphanumeric).to_string();
        let q = format!("{keep}{word}");
        ui.set_query(q.as_str().into());
        ui.set_words(Default::default());
        self.filter.borrow_mut().text = q.trim().to_string();
        self.refresh();
        self.search_server();
    }

    // ---- files from the server into a folder of the phone ----

    pub(super) fn save_from_server(self: &Rc<Self>, path: String, body: Option<Value>, name: &str) {
        self.start_save(
            desk::SaveJob::Server(path, body),
            &util::safe_name(name, "document"),
        );
    }
}

fn field_of(key: &str) -> Option<i64> {
    key.strip_prefix("cf")?.parse().ok()
}

fn proposed(v: &Value) -> Vec<Value> {
    rows(&v["pages"])
        .into_iter()
        .filter(|p| p["state"] == "suggested")
        .collect()
}

fn clean_key(o: &Open, l: &[i64]) -> String {
    let at = o.id("page").unwrap_or(0) as usize;
    let smooth = if o.on("smooth") { "-smooth" } else { "" };
    format!(
        "{}-{}{smooth}",
        l.get(at).unwrap_or(&0),
        o.id("look").unwrap_or(3)
    )
}

fn image_path(
    id: i64,
    page: &Value,
    cut: Option<&Value>,
    side: u32,
    look: &str,
    smooth: bool,
) -> String {
    let mut p = format!("/api/documents/{id}/crops/{page}/image/?side={side}");
    if let Some(k) = cut {
        let l: Vec<String> = (rows(k).iter())
            .flat_map(|c| [c[0].to_string(), c[1].to_string()])
            .collect();
        p += &format!("&corners={}", l.join(","));
    }
    if look != "original" {
        p += &format!("&look={look}{}", if smooth { "&smooth=1" } else { "" });
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_read_as_on_the_web_page() {
        assert_eq!(pages("1-2, 4", 5), Some(vec![vec![1, 2], vec![4]]));
        assert_eq!(pages("3", 3), Some(vec![vec![3]]));
        for bad in ["", "0", "2-1", "4-6", "a", "1,,2"] {
            assert_eq!(pages(bad, 5), None, "{bad}");
        }
    }

    #[test]
    fn values_become_what_the_server_keeps() {
        assert_eq!(typed_value("integer", " 12 "), Ok(json!(12)));
        assert_eq!(typed_value("float", "1,5"), Ok(json!(1.5)));
        assert_eq!(typed_value("documentlink", "#3, 4"), Ok(json!([3, 4])));
        assert_eq!(typed_value("string", ""), Ok(Value::Null));
        assert_eq!(typed_value("date", "2026-12-31"), Ok(json!("2026-12-31")));
        for (kind, bad) in [
            ("integer", "1.5"),
            ("float", "x"),
            ("date", "soon"),
            ("documentlink", "one"),
        ] {
            assert!(typed_value(kind, bad).is_err(), "{kind}: {bad}");
        }
        assert_eq!(typed_text(&json!([3, 4])), "3, 4");
    }

    #[test]
    fn pictures_of_pages_have_the_address_the_web_page_uses() {
        let k = json!([[0.0, 0.1], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        assert_eq!(
            image_path(7, &json!(2), Some(&k), 700, "bw", false),
            "/api/documents/7/crops/2/image/?side=700&corners=0.0,0.1,1.0,0.0,1.0,1.0,0.0,1.0&look=bw"
        );
        assert_eq!(
            image_path(7, &json!(1), None, 700, "original", true),
            "/api/documents/7/crops/1/image/?side=700"
        );
        assert_eq!(
            image_path(7, &json!(1), None, 700, "gray", true),
            "/api/documents/7/crops/1/image/?side=700&look=gray&smooth=1"
        );
    }
}
