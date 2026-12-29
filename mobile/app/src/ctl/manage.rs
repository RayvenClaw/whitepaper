//! Tags, correspondents, document types, storage paths, custom fields, saved views and share links.
use super::panel::*;
use super::*;
use crate::{Cell, CellKind};
use whitepaper_mobile_core::{api::Net, views};

/// Key as in the API, name of several and of one, what permissions call it.
pub(super) const KINDS: [(&str, &str, &str, &str); 4] = [
    ("tags", "Tags", "tag", "tag"),
    (
        "correspondents",
        "Correspondents",
        "correspondent",
        "correspondent",
    ),
    (
        "document_types",
        "Document types",
        "document type",
        "documenttype",
    ),
    (
        "storage_paths",
        "Storage paths",
        "storage path",
        "storagepath",
    ),
];
const ALGORITHMS: [&str; 7] = [
    "None",
    "Any word",
    "All words",
    "Exact",
    "Regular expression",
    "Fuzzy",
    "Auto",
];
const AUTO: i64 = 6;
/// Colours to choose from; any other can be typed.
const TONES: [&str; 14] = [
    "#a6cee3", "#1f78b4", "#b2df8a", "#33a02c", "#fb9a99", "#e31a1c", "#fdbf6f", "#ff7f00",
    "#cab2d6", "#6a3d9a", "#ffff99", "#b15928", "#4b5563", "#ffffff",
];
/// Type as in the API and its name.
pub(super) const FIELD_TYPES: [(&str, &str); 10] = [
    ("string", "Text"),
    ("longtext", "Long text"),
    ("integer", "Whole number"),
    ("float", "Number"),
    ("monetary", "Amount of money"),
    ("date", "Date"),
    ("boolean", "Yes / no"),
    ("select", "Selection"),
    ("url", "Link"),
    ("documentlink", "Linked documents"),
];
pub(super) const SHARE_DAYS: [(&str, &str); 5] = [
    ("1", "1 day"),
    ("7", "7 days"),
    ("30", "30 days"),
    ("365", "1 year"),
    ("", "No end"),
];

pub(super) fn swatches(key: &str, tones: &[&str], names: &[&str], at: i32) -> Cell {
    Cell {
        kind: CellKind::Swatches,
        key: key.into(),
        colors: model(
            tones
                .iter()
                .map(|t| hex_color(t).unwrap_or_default())
                .collect(),
        ),
        options: strings(names),
        at,
        ..Default::default()
    }
}

fn type_name(t: &str) -> &str {
    FIELD_TYPES.iter().find(|(k, _)| *k == t).map_or(t, |f| f.1)
}

/// How the server gives it to new documents. Correspondents and types without a rule are found by themselves; other labels
/// are not.
fn how_of(kind: &str, v: &Value) -> i64 {
    let how = v["matching_algorithm"].as_i64().unwrap_or(1);
    match (how, s(v, "match").trim()) {
        (0 | AUTO, _) => how,
        (_, "") if kind == "correspondents" || kind == "document_types" => AUTO,
        _ => how,
    }
}

impl Ctl {
    /// The server knows something new or different: so does the phone, without waiting for a sync.
    fn learn(self: &Rc<Self>, kind: &'static str, v: Value) {
        self.with_store(
            move |s| s.learn(kind, &v),
            |c, r| {
                c.report(r);
                c.draw_board();
            },
        );
    }
    fn unlearn(self: &Rc<Self>, kind: &'static str, id: i64) {
        self.with_store(
            move |s| s.unlearn(kind, id),
            |c, r| {
                c.report(r);
                c.draw_board();
                c.sync(false);
            },
        );
    }

    pub(super) fn open_manage(self: &Rc<Self>) {
        self.open_board(
            Board::new("Manage")
                .view(|c, _| {
                    let i = c.icons();
                    let icons = [i.get_label(), i.get_person(), i.get_doc(), i.get_folder()];
                    let mut l: Vec<Cell> = KINDS
                        .iter()
                        .zip(icons)
                        .filter(|(k, _)| c.can(&format!("view_{}", k.3)))
                        .map(|(k, i)| {
                            let hint = match k.0 {
                                "tags" => {
                                    "Colours, inbox tag, what new documents get by themselves"
                                }
                                "storage_paths" => {
                                    "How files are sorted into folders on the server"
                                }
                                _ => "",
                            };
                            c.nav(k.0, i, k.1, hint)
                        })
                        .collect();
                    for (perm, key, icon, t, hint) in [
                        (
                            "view_customfield",
                            "fields",
                            i.get_edit(),
                            "Custom fields",
                            "Amounts, dates and whatever else you keep with documents",
                        ),
                        (
                            "view_savedview",
                            "views",
                            i.get_view(),
                            "Saved views",
                            "What stands on the start page, and what goes",
                        ),
                        (
                            "view_sharelink",
                            "links",
                            i.get_share(),
                            "Share links",
                            "All links to your documents, and taking them back",
                        ),
                    ] {
                        if c.can(perm) {
                            l.push(c.nav(key, icon, t, hint));
                        }
                    }
                    vec![block("", l)]
                })
                .act(|c, _, k, _| match k {
                    "fields" => c.open_fields(),
                    "views" => c.open_views(),
                    "links" => c.open_links(None),
                    k => {
                        if let Some(i) = KINDS.iter().position(|x| x.0 == k) {
                            c.open_kind(i);
                        }
                    }
                }),
        );
    }

    // ---- tags, correspondents, types, storage paths ----

    pub(super) fn open_kind(self: &Rc<Self>, at: usize) {
        let (kind, title, one, perm) = KINDS[at];
        let mut b = Board::new(title)
            .search()
            .view(move |c, o| {
                let raw = c.raw(kind);
                let counts: HashMap<i64, i64> =
                    c.kind(kind).iter().map(|e| (e.id, e.count)).collect();
                let mut l: Vec<Cell> = raw
                    .iter()
                    .filter(|(_, v)| o.wanted(s(v, "name")))
                    .map(|(id, v)| {
                        let how = how_of(kind, v) as usize;
                        let rule = match (how, s(v, "match")) {
                            (6, _) => "found by itself".into(),
                            // a rule that looks for words is none without them
                            (0, _) | (_, "") => String::new(),
                            (_, m) => format!("{}: {m}", ALGORITHMS.get(how).unwrap_or(&"")),
                        };
                        let n = counts.get(id).copied().unwrap_or(0) as usize;
                        let mut hint = vec![count(n, "document")];
                        if v["is_inbox_tag"] == true {
                            hint.push("inbox".into());
                        }
                        hint.push(rule);
                        hint.retain(|h| !h.is_empty());
                        Cell {
                            tint: hex_color(s(v, "color")).unwrap_or_default(),
                            ..with_value(
                                c.nav(
                                    "edit",
                                    c.icons().get_label(),
                                    s(v, "name"),
                                    &hint.join(" · "),
                                ),
                                &id.to_string(),
                            )
                        }
                    })
                    .collect();
                if l.is_empty() {
                    l.push(note(if raw.is_empty() {
                        "There are none yet."
                    } else {
                        "Nothing here is called that."
                    }));
                }
                vec![block("", l)]
            })
            .act(move |c, _, k, v| match k {
                "add" => c.open_entity(at, Value::Null),
                "edit" => {
                    if let Some(e) = v.parse().ok().and_then(|id| c.raw_one(kind, id)) {
                        c.open_entity(at, e);
                    }
                }
                _ => {}
            });
        if self.can(&format!("add_{perm}")) {
            b = b.add(&format!("New {one}"));
        }
        self.open_board(b);
    }

    fn open_entity(self: &Rc<Self>, at: usize, e: Value) {
        let (kind, _, one, perm) = KINDS[at];
        let id = e["id"].as_i64();
        let may = self.can(&format!(
            "{}_{perm}",
            if id.is_some() { "change" } else { "add" }
        ));
        let verb = if id.is_some() { "Edit" } else { "New" };
        let mut b = Board::new(&format!("{verb} {one}"))
            .form(move |_| {
                json!({"name": s(&e, "name"), "color": e["color"].as_str().unwrap_or(TONES[0]),
                    "is_inbox_tag": e["is_inbox_tag"] == true, "path": s(&e, "path"),
                    "matching_algorithm": how_of(kind, &e),
                    "match": s(&e, "match"), "is_insensitive": e["is_insensitive"] != false})
            })
            .view(move |c, o| {
                let mut l = vec![field(o, "name", "Name", "")];
                if kind == "tags" {
                    let now = o.text("color").to_lowercase();
                    let chosen = TONES.iter().position(|t| *t == now);
                    l.push(swatches(
                        "tone",
                        &TONES,
                        &TONES,
                        chosen.map_or(-1, |i| i as i32),
                    ));
                    l.push(exact(o, "color", "Colour", "Or any other, like #1f78b4"));
                    l.push(toggle(
                        o,
                        "is_inbox_tag",
                        "Inbox tag",
                        "New documents get it, until you have checked them",
                    ));
                }
                if kind == "storage_paths" {
                    l.push(exact(
                        o,
                        "path",
                        "Path template",
                        "Like {{ created_year }}/{{ correspondent }}/{{ title }}",
                    ));
                }
                let how = o.id("matching_algorithm").unwrap_or(0) as usize;
                let mut m = vec![c.choose(
                    "how",
                    "Give it to new documents by",
                    ALGORITHMS.get(how).unwrap_or(&"None"),
                    false,
                )];
                match how {
                    0 => {}
                    6 => m.push(note(if kind == "correspondents" {
                        "Found by its name in the text, and by what the documents that have it already have in common."
                    } else {
                        "Learns from the documents that have it already, from three on."
                    })),
                    _ => {
                        m.push(exact(o, "match", "Text to look for in new documents", ""));
                        m.push(toggle(
                            o,
                            "is_insensitive",
                            "Upper and lower case are the same",
                            "",
                        ));
                    }
                }
                let mut out = vec![block("", l), block("By itself", m)];
                if id.is_some() {
                    let mut l = vec![button("show", "Show its documents")];
                    if c.can(&format!("delete_{perm}")) {
                        l.push(danger("delete", "Delete"));
                    }
                    out.push(block("", l));
                }
                out
            })
            .act(move |c, o, k, v| match k {
                "set:tone" => {
                    if let Some(t) = v.parse::<usize>().ok().and_then(|i| TONES.get(i)) {
                        o.form
                            .borrow_mut()
                            .as_object_mut()
                            .map(|f| f.remove("tone"));
                        o.put("color", *t);
                    }
                }
                "how" => {
                    let at = o.id("matching_algorithm").unwrap_or(0) as usize;
                    let o = o.clone();
                    c.choose_word(
                        "Give it to new documents by",
                        &ALGORITHMS,
                        at,
                        move |c, i| {
                            o.put("matching_algorithm", i as i64);
                            c.draw_board();
                        },
                    );
                }
                "show" => {
                    c.close_boards();
                    c.show_only(|f| match kind {
                        "tags" => f.tags = id.into_iter().collect(),
                        "correspondents" => f.correspondent = id,
                        "document_types" => f.document_type = id,
                        _ => f.storage_path = id,
                    });
                }
                "delete" => {
                    let (Some(id), o) = (id, o.clone()) else {
                        return;
                    };
                    c.ask(
                        &format!("Delete “{}”?", o.text("name")),
                        "The documents keep existing; only the link is removed.",
                        "Delete",
                        true,
                        move |c| {
                            c.work(
                                &o,
                                move |c| c.call("DELETE", &format!("/api/{kind}/{id}/"), None),
                                move |c, _| {
                                    c.unlearn(kind, id);
                                    c.close_board();
                                },
                            )
                        },
                    );
                }
                "save" => {
                    let mut b = o.form.borrow().clone();
                    b["name"] = o.text("name").trim().into();
                    if s(&b, "name").is_empty() {
                        return c.complain(o, "It needs a name.");
                    }
                    if kind == "tags" && hex_color(s(&b, "color")).is_none() {
                        return c.complain(o, "The colour must look like #1f78b4.");
                    }
                    if kind == "storage_paths" && s(&b, "path").trim().is_empty() {
                        return c.complain(o, "It needs a path template.");
                    }
                    if let Some(b) = b.as_object_mut() {
                        if kind != "tags" {
                            b.remove("color");
                            b.remove("is_inbox_tag");
                        }
                        if kind != "storage_paths" {
                            b.remove("path");
                        }
                    }
                    c.work(
                        o,
                        move |c| match id {
                            Some(id) => c.call("PATCH", &format!("/api/{kind}/{id}/"), Some(&b)),
                            None => c.call("POST", &format!("/api/{kind}/"), Some(&b)),
                        },
                        move |c, v| {
                            c.learn(kind, v);
                            c.close_board();
                            c.toast("Saved.");
                        },
                    );
                }
                _ => {}
            });
        if may {
            b = b.save("Save");
        }
        self.open_board(b);
    }

    // ---- custom fields ----

    pub(super) fn open_fields(self: &Rc<Self>) {
        let mut b = Board::new("Custom fields")
            .search()
            .view(|c, o| {
                let raw = c.raw("custom_fields");
                let counts: HashMap<i64, i64> = (c.engine.store())
                    .and_then(|s| s.entities("custom_fields"))
                    .unwrap_or_default()
                    .iter()
                    .map(|e| (e.id, e.count))
                    .collect();
                let mut l: Vec<Cell> = raw
                    .iter()
                    .filter(|(_, v)| o.wanted(s(v, "name")))
                    .map(|(id, v)| {
                        let n = counts.get(id).copied().unwrap_or(0) as usize;
                        let hint = format!("{} · {}", type_name(s(v, "data_type")), count(n, "document"));
                        with_value(c.nav("edit", c.icons().get_edit(), s(v, "name"), &hint), &id.to_string())
                    })
                    .collect();
                if l.is_empty() {
                    l.push(note(if raw.is_empty() {
                        "No custom fields yet. They keep what is no text: until when a bill is due, or its amount."
                    } else {
                        "Nothing here is called that."
                    }));
                }
                vec![block("", l)]
            })
            .act(|c, _, k, v| match k {
                "add" => c.open_field(Value::Null),
                "edit" => {
                    if let Some(f) = v.parse().ok().and_then(|id| c.raw_one("custom_fields", id)) {
                        c.open_field(f);
                    }
                }
                _ => {}
            });
        if self.can("add_customfield") {
            b = b.add("New custom field");
        }
        self.open_board(b);
    }

    fn open_field(self: &Rc<Self>, f: Value) {
        let id = f["id"].as_i64();
        let may = self.can(if id.is_some() {
            "change_customfield"
        } else {
            "add_customfield"
        });
        let extra = f["extra_data"].clone();
        let mut b = Board::new(if id.is_some() { "Edit custom field" } else { "New custom field" })
            .form(move |_| {
                let mut options = rows(&f["extra_data"]["select_options"]);
                if options.is_empty() {
                    options.push(json!({"label": ""}));
                }
                let mut v = json!({"name": s(&f, "name"), "data_type": f["data_type"].as_str().unwrap_or("string"),
                    "currency": s(&f["extra_data"], "default_currency"), "options": options.len()});
                for (i, o) in options.iter().enumerate() {
                    v[format!("option{i}")] = s(o, "label").into();
                    v[format!("id{i}")] = o["id"].clone();
                }
                v
            })
            .view(move |c, o| {
                let t = o.text("data_type");
                let mut l = vec![field(o, "name", "Name", "")];
                if id.is_some() {
                    l.push(fact("Type (cannot be changed later)", type_name(&t)));
                } else {
                    l.push(c.choose("type", "Type", type_name(&t), false));
                }
                if t == "monetary" {
                    l.push(exact(o, "currency", "Usual currency", "Three letters, like EUR"));
                }
                let mut out = vec![block("", l)];
                if t == "select" {
                    let n = o.id("options").unwrap_or(0);
                    let mut l: Vec<Cell> = (0..n)
                        .filter(|i| o.get(&format!("gone{i}")) != true)
                        .map(|i| field(o, &format!("option{i}"), &format!("Option {}", i + 1), ""))
                        .collect();
                    l.push(buttons("options", &["Add option", "Remove the last"]));
                    if id.is_some() {
                        l.push(note("Documents with a removed option no longer show a choice. To remove one, empty its field."));
                    }
                    out.push(block("Options", l));
                }
                if id.is_some() && c.can("delete_customfield") {
                    out.push(block("", vec![button("show", "Show its documents"), danger("delete", "Delete")]));
                }
                out
            })
            .act(move |c, o, k, v| match k {
                "type" => {
                    let now = o.text("data_type");
                    let at = FIELD_TYPES.iter().position(|t| t.0 == now).unwrap_or(0);
                    let o = o.clone();
                    let names: Vec<&str> = FIELD_TYPES.iter().map(|t| t.1).collect();
                    c.choose_word("Type", &names, at, move |c, i| {
                        o.put("data_type", FIELD_TYPES[i].0);
                        c.draw_board();
                    });
                }
                "options" => {
                    let n = o.id("options").unwrap_or(0);
                    if v == "0" {
                        o.put(&format!("option{n}"), "");
                        o.put(&format!("id{n}"), Value::Null);
                        o.put("options", n + 1);
                    } else if n > 1 {
                        o.put("options", n - 1);
                    }
                    c.draw_board();
                }
                "show" => {
                    let Some(id) = id else { return };
                    c.close_boards();
                    c.show_only(|f| f.field = Some((id, "exists".into(), json!(true))));
                }
                "delete" => {
                    let (Some(id), o) = (id, o.clone()) else { return };
                    c.ask(
                        &format!("Delete the field “{}”?", o.text("name")),
                        "Its value is removed from every document that has one.",
                        "Delete",
                        true,
                        move |c| {
                            c.work(&o, move |c| c.call("DELETE", &format!("/api/custom_fields/{id}/"), None), move |c, _| {
                                c.unlearn("custom_fields", id);
                                c.close_board();
                            })
                        },
                    );
                }
                "save" => {
                    let (name, t) = (o.text("name").trim().to_string(), o.text("data_type"));
                    if name.is_empty() {
                        return c.complain(o, "It needs a name.");
                    }
                    let mut x = extra.clone();
                    if t == "select" {
                        let options: Vec<Value> = (0..o.id("options").unwrap_or(0))
                            .filter_map(|i| {
                                let label = o.text(&format!("option{i}")).trim().to_string();
                                let known = o.get(&format!("id{i}"));
                                (!label.is_empty()).then(|| match known {
                                    Value::Null => json!({"label": label}),
                                    k => json!({"id": k, "label": label}),
                                })
                            })
                            .collect();
                        if options.is_empty() {
                            return c.complain(o, "Add at least one option.");
                        }
                        x["select_options"] = options.into();
                    }
                    if t == "monetary" {
                        let m = o.text("currency").trim().to_uppercase();
                        if !m.is_empty() && (m.len() != 3 || !m.bytes().all(|b| b.is_ascii_uppercase())) {
                            return c.complain(o, "A currency has three letters, like EUR.");
                        }
                        x["default_currency"] = if m.is_empty() { Value::Null } else { m.into() };
                    }
                    let mut b = json!({"name": name, "data_type": t});
                    if !x.is_null() {
                        b["extra_data"] = x;
                    }
                    c.work(
                        o,
                        move |c| match id {
                            Some(id) => c.call("PATCH", &format!("/api/custom_fields/{id}/"), Some(&b)),
                            None => c.call("POST", "/api/custom_fields/", Some(&b)),
                        },
                        |c, v| {
                            c.learn("custom_fields", v);
                            c.close_board();
                            c.toast("Saved.");
                        },
                    );
                }
                _ => {}
            });
        if may {
            b = b.save("Save");
        }
        self.open_board(b);
    }

    // ---- saved views ----

    fn open_views(self: &Rc<Self>) {
        self.open_board(
            Board::new("Saved views")
                .search()
                .view(|c, o| {
                    let all = c.views();
                    let mut l: Vec<Cell> = all
                        .iter()
                        .filter(|v| o.wanted(&v.name))
                        .map(|v| {
                            let hint = if v.front { "On the start page" } else { "" };
                            with_value(
                                c.nav("view", c.icons().get_view(), &v.name, hint),
                                &v.id.to_string(),
                            )
                        })
                        .collect();
                    if l.is_empty() {
                        l.push(note(
                            "No saved views. Filter the documents and choose “Save as a view”.",
                        ));
                    }
                    vec![block("", l)]
                })
                .act(|c, _, k, v| {
                    if k == "view"
                        && let Ok(id) = v.parse()
                    {
                        c.open_view(id);
                    }
                }),
        );
    }

    fn open_view(self: &Rc<Self>, id: i64) {
        let Some(v) = self.raw_one("saved_views", id) else {
            return;
        };
        let mine = v["user_can_change"] != false;
        self.open_board(
            Board::new(s(&v, "name"))
                .view(move |c, _| {
                    let front = c.views().iter().any(|v| v.id == id && v.front);
                    let mut l = vec![
                        primary("open", "Show its documents"),
                        switch(
                            "front",
                            "On the start page",
                            "Here and on the web page",
                            front,
                        ),
                    ];
                    if mine && c.can("change_savedview") {
                        l.push(button("rename", "Rename"));
                    }
                    if mine && c.can("delete_savedview") {
                        l.push(danger("delete", "Delete"));
                    }
                    vec![block("", l)]
                })
                .act(move |c, o, k, v| match k {
                    "open" => {
                        c.close_boards();
                        c.choose_view(id);
                    }
                    "set:front" => {
                        let on = v == "1";
                        c.work(
                            o,
                            move |c| front(c, id, on),
                            |c, a| {
                                c.with_store(
                                    move |s| s.set("account", &a.to_string()),
                                    |c, r| {
                                        c.report(r);
                                        c.draw_board();
                                    },
                                );
                            },
                        );
                    }
                    "rename" => {
                        let o = o.clone();
                        c.dialog_text("Rename this view", "", "Name", "Rename", move |c, name| {
                            let name = name.trim().to_string();
                            if name.is_empty() {
                                return;
                            }
                            c.work(
                                &o,
                                move |c| {
                                    c.call(
                                        "PATCH",
                                        &format!("/api/saved_views/{id}/"),
                                        Some(&json!({"name": name})),
                                    )
                                },
                                |c, v| {
                                    c.learn("saved_views", v);
                                    c.close_board();
                                },
                            );
                        });
                    }
                    "delete" => {
                        let o = o.clone();
                        c.ask(
                            "Delete this view?",
                            "The documents in it are not touched.",
                            "Delete",
                            true,
                            move |c| {
                                c.work(
                                    &o,
                                    move |c| {
                                        c.call("DELETE", &format!("/api/saved_views/{id}/"), None)
                                    },
                                    move |c, _| {
                                        c.unlearn("saved_views", id);
                                        c.close_board();
                                    },
                                )
                            },
                        );
                    }
                    _ => {}
                }),
        );
    }

    /// The conditions and the order the document list has now, for the server. `base`: the view they come on top of.
    fn as_view(f: &Filter, name: &str, base: Option<&Value>) -> Value {
        let (field, down) = f.order.field();
        let mut b = json!({"name": name, "sort_field": field, "sort_reverse": down != f.reverse,
            "filter_rules": views::rules(f, base)});
        // the view's own order counts until another one is chosen
        if let Some(v) = base.filter(|v| v["sort_field"].is_string())
            && f.order == Order::Created
            && !f.reverse
        {
            b["sort_field"] = v["sort_field"].clone();
            b["sort_reverse"] = v["sort_reverse"].clone();
        }
        b
    }

    /// Keep the conditions the document list has now: as a view, or in the place of those of the view that is open.
    pub(super) fn save_view(self: &Rc<Self>) {
        let f = self.filter.borrow().clone();
        let view = f.view.and_then(|id| self.raw_one("saved_views", id));
        let view = view.filter(|v| v["user_can_change"] != false && self.can("change_savedview"));
        let (Some(id), Some(v)) = (f.view, view) else {
            return self.save_new_view();
        };
        let name = s(&v, "name").to_string();
        self.ui().set_sheet(Sheet::None);
        self.open_board(
            Board::new("Save as a view")
                .view(move |_, _| {
                    vec![block(
                        "",
                        vec![
                            note("What you filter by now can be kept in the view that is open, or as another one."),
                            primary("change", &format!("Change “{name}”")),
                            button("new", "Save as a new view"),
                        ],
                    )]
                })
                .act(move |c, o, k, _| match k {
                    "change" => {
                        let b = Self::as_view(&f, s(&v, "name"), Some(&v));
                        c.work(
                            o,
                            move |c| {
                                c.call("PATCH", &format!("/api/saved_views/{id}/"), Some(&b))
                            },
                            move |c, v| {
                                c.learn("saved_views", v);
                                c.close_board();
                                // its conditions are the view's now
                                c.choose_view(id);
                                c.toast("The view was changed.");
                                c.sync(false);
                            },
                        );
                    }
                    "new" => {
                        c.close_board();
                        c.save_new_view();
                    }
                    _ => {}
                }),
        );
    }

    fn save_new_view(self: &Rc<Self>) {
        let f = self.filter.borrow().clone();
        let what = if f.on_phone {
            "Which files are on this phone is not part of it."
        } else {
            "It shows the documents that meet these conditions, here and on the web page."
        };
        self.dialog_text("Save as a view", what, "Name", "Save", move |c, name| {
            let name = name.trim().to_string();
            if name.is_empty() {
                return c.toast("The view needs a name.");
            }
            let base = f.view.and_then(|id| c.raw_one("saved_views", id));
            let mut b = Self::as_view(&f, &name, base.as_ref());
            b["show_in_sidebar"] = true.into();
            b["show_on_dashboard"] = false.into();
            c.ask_server(
                move |c| c.call("POST", "/api/saved_views/", Some(&b)),
                |c, v| {
                    c.learn("saved_views", v);
                    c.ui().set_sheet(Sheet::None);
                    c.toast("The view was saved.");
                    // its documents, if only the server can tell
                    c.sync(false);
                },
            );
        });
    }

    // ---- share links ----

    /// The links of one document, or all of them.
    pub(super) fn open_links(self: &Rc<Self>, doc: Option<i64>) {
        let (days, version) = self.share_habits();
        let mut b = Board::new("Share links")
            .load(move |c| match doc {
                Some(id) => c.get("/api/share_links/", &[("document", id.to_string())]),
                None => c.get("/api/share_links/", &[("page_size", "1000".into())]),
            })
            .form(move |_| json!({"days": days, "version": version}))
            .view(move |c, o| {
                let mut out = vec![];
                if doc.is_some() && c.can("add_sharelink") {
                    let at = o.id("days").unwrap_or(1) as usize;
                    out.push(block("New link", vec![
                        note("Anyone with the link can download this document without signing in."),
                        c.choose("days", "Valid for", SHARE_DAYS[at.min(4)].1, false),
                        segments("version", "", &["Searchable PDF", "Original"], o.id("version").unwrap_or(0) as usize),
                        primary("create", "Create link"),
                    ]));
                }
                let base = c.server_address();
                let links = rows(&o.data.borrow());
                for l in links.iter().filter(|l| o.wanted(s(l, "document_title"))) {
                    let end = s(l, "expiration");
                    let over = util::is_past(end);
                    let mut cells = vec![];
                    if doc.is_none() {
                        cells.push(with_value(
                            c.nav("doc", c.icons().get_doc(), s(l, "document_title"), ""),
                            &l["document"].to_string(),
                        ));
                    }
                    cells.push(fact("Valid until", &match (end, over) {
                        ("", _) => "No end".to_string(),
                        (e, true) => format!("{}, expired", util::nice_time(e)),
                        (e, _) => util::nice_time(e),
                    }));
                    let id = l["id"].to_string();
                    let url = format!("{base}/share/{}", s(l, "slug"));
                    if !over {
                        cells.push(code(&url));
                        cells.push(with_value(button("send", "Send or copy"), &url));
                    }
                    if c.can("delete_sharelink") {
                        cells.push(with_value(danger("revoke", "Revoke"), &id));
                    }
                    out.push(block("", cells));
                }
                if links.is_empty() {
                    out.push(block("", vec![note("There are no share links.")]));
                }
                out
            })
            .act(move |c, o, k, v| match k {
                "days" => {
                    let o = o.clone();
                    let names: Vec<&str> = SHARE_DAYS.iter().map(|d| d.1).collect();
                    let at = o.id("days").unwrap_or(1) as usize;
                    c.choose_word("Valid for", &names, at, move |c, i| {
                        o.put("days", i as i64);
                        c.draw_board();
                    });
                }
                "create" => {
                    let days = SHARE_DAYS[(o.id("days").unwrap_or(1) as usize).min(4)].0;
                    let end = days.parse().ok().and_then(util::in_days);
                    let b = json!({"document": doc, "expiration": end,
                        "file_version": if o.id("version") == Some(1) { "original" } else { "archive" }});
                    c.work(o, move |c| c.call("POST", "/api/share_links/", Some(&b)), |c, v| {
                        let url = format!("{}/share/{}", c.server_address(), s(&v, "slug"));
                        c.send_text(&url);
                        c.reload_board();
                    });
                }
                "send" => c.send_text(v),
                "doc" => {
                    if let Ok(id) = v.parse() {
                        c.close_boards();
                        c.open_doc(id);
                    }
                }
                "revoke" => {
                    let (o, id) = (o.clone(), v.to_string());
                    c.ask("Revoke this link?", "It stops working for everyone who has it.", "Revoke", true, move |c| {
                        c.work(&o, move |c| c.call("DELETE", &format!("/api/share_links/{id}/"), None), |c, _| {
                            c.toast("The link was revoked.");
                            c.reload_board();
                        })
                    });
                }
                _ => {}
            });
        if doc.is_none() {
            b = b.search();
        }
        self.open_board(b);
    }

    /// The address links begin with.
    fn server_address(&self) -> String {
        self.get("server").unwrap_or_default()
    }

    /// What a new link has chosen already: the place in `SHARE_DAYS`, and whether the original.
    pub(super) fn share_habits(&self) -> (i64, i64) {
        (
            self.number("share_days", 1).clamp(0, 4) as i64,
            self.number("share_version", 0).clamp(0, 1) as i64,
        )
    }

    pub(super) fn send_text(self: &Rc<Self>, t: &str) {
        let t = t.to_string();
        self.ask_phone(move |p| p.send_text(&t));
    }
}

/// Put a view on the start page or take it off, for this account everywhere. The account as it is then.
fn front(c: &api::Client, id: i64, on: bool) -> Net<Value> {
    let mut a = c.get("/api/ui_settings/", &[])?;
    let mut l = ints(&a["settings"]["saved_views"]["dashboard_views_visible_ids"]);
    l.retain(|v| *v != id);
    if on {
        l.push(id);
    }
    if !a["settings"]["saved_views"].is_object() {
        a["settings"]["saved_views"] = json!({});
    }
    a["settings"]["saved_views"]["dashboard_views_visible_ids"] = l.into();
    c.call(
        "POST",
        "/api/ui_settings/",
        Some(&json!({"settings": a["settings"]})),
    )?;
    Ok(a)
}
