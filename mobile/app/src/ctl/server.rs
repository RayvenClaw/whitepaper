//! What administrators do: users and groups, the server's backup, its settings and state, moving in from
//! paperless-ngx.
use super::panel::*;
use super::*;
use crate::Cell;
use std::io::{Read, Seek, SeekFrom};
use whitepaper_mobile_core::api::{Client, Net};

const ACTIONS: [&str; 4] = ["view", "add", "change", "delete"];
/// What a permission can be about. (Mail and workflows exist for other clients only.)
const SUBJECTS: [(&str, &str); 14] = [
    ("document", "Documents"),
    ("tag", "Tags"),
    ("correspondent", "Correspondents"),
    ("documenttype", "Document types"),
    ("storagepath", "Storage paths"),
    ("customfield", "Custom fields"),
    ("savedview", "Saved views"),
    ("sharelink", "Share links"),
    ("note", "Notes"),
    ("paperlesstask", "Tasks"),
    ("uisettings", "Own settings"),
    ("user", "Users"),
    ("group", "Groups"),
    ("applicationconfiguration", "Configuration"),
];
const PRESETS: [&str; 3] = [
    "Standard user (manage own documents)",
    "Read only",
    "No permissions (set later)",
];
const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const KEEP: [(&str, &str); 5] = [
    ("keep_last", "Keep last"),
    ("keep_daily", "Keep daily"),
    ("keep_weekly", "Keep weekly"),
    ("keep_monthly", "Keep monthly"),
    ("keep_yearly", "Keep yearly"),
];
const MODES: [(&str, &str); 4] = [
    ("skip", "Only files without any text"),
    ("redo", "Also files where some pages have none"),
    ("force", "Always, also files that have their text"),
    ("off", "Never"),
];
const EXPORT: &str = "docker compose exec webserver document_exporter ../export --zip";
/// An archive is sent in parts of this size: small enough for proxies that limit requests.
const PART: u64 = 16 * 1024 * 1024;

/// The permissions a new account gets by one choice, as on the web page.
fn preset(i: usize) -> Vec<String> {
    let own = [
        "document",
        "tag",
        "correspondent",
        "documenttype",
        "storagepath",
        "savedview",
        "sharelink",
        "note",
    ];
    let mut l: Vec<String> = match i {
        0 => (own.iter())
            .flat_map(|m| ACTIONS.map(|a| format!("{a}_{m}")))
            .collect(),
        1 => own.iter().map(|m| format!("view_{m}")).collect(),
        _ => return vec![],
    };
    for p in [
        "view_customfield",
        "view_uisettings",
        "add_uisettings",
        "change_uisettings",
    ] {
        l.push(p.into());
    }
    if i == 0 {
        l.extend(["view_paperlesstask".into(), "change_paperlesstask".into()]);
    }
    l
}

fn words(v: &Value) -> Vec<String> {
    rows(v)
        .iter()
        .filter_map(|p| p.as_str().map(str::to_string))
        .collect()
}

fn size(v: &Value) -> String {
    util::human_size(v.as_u64().unwrap_or(0))
}

/// The parts of an answer that names several things, e.g. "3 tags, 1 correspondent".
fn listed(v: &Value, names: &[(&str, &str)]) -> String {
    names
        .iter()
        .map(|(k, one)| count(v[k].as_u64().unwrap_or(0) as usize, one))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Send an archive in parts; goes on where an earlier attempt stopped.
fn send_archive(c: &Client, f: &mut File, name: &str, stop: &AtomicBool) -> Net<Value> {
    let size = f.metadata()?.len();
    if size == 0 {
        return Err(NetError::Local("This file is empty.".into()));
    }
    let mut job = c.get("/api/import/", &[])?;
    let mut failures = 0;
    loop {
        let same = s(&job, "name") == name && job["size"].as_u64() == Some(size);
        let at = match s(&job, "state") {
            "uploading" if same => job["received"].as_u64().unwrap_or(0),
            // all of it arrived
            "checking" | "ready" if same && failures > 0 => return Ok(job),
            _ => 0,
        };
        if stop.load(Ordering::Relaxed) {
            return Err(NetError::Cancelled);
        }
        let mut part = vec![];
        f.seek(SeekFrom::Start(at))?;
        f.take(PART).read_to_end(&mut part)?;
        let q = [
            ("name", name.to_string()),
            ("size", size.to_string()),
            ("offset", at.to_string()),
        ];
        match c.put_part("/api/import/upload/", &q, part) {
            Ok(v) => {
                failures = 0;
                let (got, more) = (
                    v["received"].as_u64().unwrap_or(0),
                    s(&v, "state") == "uploading",
                );
                on_screen(move |c| c.show_sent(got, size));
                if !more {
                    return Ok(v);
                }
                job = v;
            }
            Err(e) if e.temporary() && failures < 6 => {
                // a lost connection: wait, ask how much arrived, and go on from there
                failures += 1;
                std::thread::sleep(Duration::from_secs(1 << failures));
                if let Ok(v) = c.get("/api/import/", &[]) {
                    job = v;
                }
            }
            Err(e) => return Err(e),
        }
    }
}

impl Ctl {
    pub(super) fn open_administration(self: &Rc<Self>) {
        self.open_board(
            Board::new("Administration")
                .view(|c, _| {
                    let i = c.icons();
                    let mut l = vec![];
                    if c.can("view_user") {
                        l.push(c.nav(
                            "users",
                            i.get_person(),
                            "Users and groups",
                            "Accounts and what they may do",
                        ));
                    }
                    if c.is_admin() {
                        l.push(c.nav(
                            "backup",
                            i.get_backup(),
                            "Server backup",
                            "Local archives and Proxmox Backup Server",
                        ));
                        l.push(c.nav(
                            "config",
                            i.get_settings(),
                            "Server settings",
                            "Text recognition, file names, trash, name",
                        ));
                    }
                    l.push(c.nav(
                        "status",
                        i.get_gear(),
                        "State and numbers",
                        "Version, storage, what is in the archive",
                    ));
                    if c.is_admin() {
                        l.push(c.nav(
                            "import",
                            i.get_upload(),
                            "Import from paperless-ngx",
                            "A whole archive with everything in it",
                        ));
                    }
                    vec![
                        block("", l),
                        block(
                            "",
                            vec![note(
                                "Paired phones reach these at home or over the VPN only.",
                            )],
                        ),
                    ]
                })
                .act(|c, _, k, _| match k {
                    "users" => c.open_users(),
                    "backup" => c.open_server_backup(),
                    "config" => c.open_config(),
                    "status" => c.open_status(),
                    "import" => c.open_import(),
                    _ => {}
                }),
        );
    }

    // ---- users and groups ----

    fn open_users(self: &Rc<Self>) {
        self.open_board(
            Board::new("Users and groups")
                .load(|c| {
                    let all = || [("page_size", "1000".to_string())];
                    let groups = rows(&c.get("/api/groups/", &all())?);
                    Ok(json!({"users": rows(&c.get("/api/users/", &all())?), "groups": groups}))
                })
                .view(|c, o| {
                    let d = o.data.borrow();
                    let mut l: Vec<Cell> = rows(&d["users"])
                        .iter()
                        .map(|u| {
                            let name = [s(u, "first_name"), s(u, "last_name")].join(" ");
                            let role = match (u["is_superuser"] == true, u["is_staff"] == true) {
                                (true, _) => "Superuser",
                                (_, true) => "Staff",
                                _ => "User",
                            };
                            let mut hint = vec![name.trim().to_string(), role.into()];
                            if u["is_active"] != true {
                                hint.push("disabled".into());
                            }
                            if u["is_mfa_enabled"] == true {
                                hint.push("two-factor".into());
                            }
                            hint.retain(|h| !h.is_empty());
                            with_value(
                                c.nav(
                                    "user",
                                    c.icons().get_person(),
                                    s(u, "username"),
                                    &hint.join(" · "),
                                ),
                                &u["id"].to_string(),
                            )
                        })
                        .collect();
                    if c.can("add_user") {
                        l.push(button("add-user", "New user"));
                    }
                    let users = rows(&d["users"]);
                    let mut g: Vec<Cell> = rows(&d["groups"])
                        .iter()
                        .map(|g| {
                            let m: Vec<&str> = (users.iter())
                                .filter(|u| {
                                    ints(&u["groups"]).contains(&g["id"].as_i64().unwrap_or(0))
                                })
                                .map(|u| s(u, "username"))
                                .collect();
                            let hint = if m.is_empty() {
                                "No members".into()
                            } else {
                                m.join(", ")
                            };
                            with_value(
                                c.nav("group", c.icons().get_label(), s(g, "name"), &hint),
                                &g["id"].to_string(),
                            )
                        })
                        .collect();
                    if c.can("add_group") {
                        g.push(button("add-group", "New group"));
                    }
                    if g.is_empty() {
                        g.push(note("No groups."));
                    }
                    vec![block("Users", l), block("Groups", g)]
                })
                .act(|c, o, k, v| {
                    let d = o.data.borrow().clone();
                    let one = |kind: &str| {
                        rows(&d[kind])
                            .into_iter()
                            .find(|x| x["id"].as_i64() == v.parse().ok())
                            .unwrap_or_default()
                    };
                    match k {
                        "user" => c.open_user(one("users"), rows(&d["groups"])),
                        "add-user" => c.open_user(Value::Null, rows(&d["groups"])),
                        "group" => c.open_group(one("groups")),
                        "add-group" => c.open_group(Value::Null),
                        _ => {}
                    }
                }),
        );
    }

    fn open_user(self: &Rc<Self>, u: Value, groups: Vec<Value>) {
        let id = u["id"].as_i64();
        let root = self.is_admin();
        let me = self.account()["user"].clone();
        let touch = root || u["is_superuser"] != true;
        let before = u.clone();
        let mut b = Board::new(if id.is_some() { "Edit user" } else { "New user" })
            .form(move |_| {
                let perms = if id.is_some() { words(&u["user_permissions"]) } else { preset(0) };
                json!({"username": s(&u, "username"), "password": "", "user_permissions": perms, "groups": ints(&u["groups"]),
                    "is_superuser": u["is_superuser"] == true, "is_active": u["is_active"] != false})
            })
            .view({
                let (groups, before, me) = (groups.clone(), before.clone(), me.clone());
                move |c, o| {
                    let mut out = vec![block("", vec![
                        exact(o, "username", "Username", ""),
                        secret(o, "password", if id.is_some() { "New password (leave empty to keep)" } else { "Password" }, "At least 8 characters"),
                    ])];
                    let n = words(&o.get("user_permissions")).len();
                    out.push(block("Permissions", vec![
                        note(&format!("{} chosen, besides those of the groups.", count(n, "permission"))),
                        button("preset", "Choose a set"),
                        button("perms", "Individual permissions"),
                    ]));
                    if !groups.is_empty() {
                        let mine = ints(&o.get("groups"));
                        let l = (groups.iter())
                            .map(|g| {
                                let gid = g["id"].as_i64().unwrap_or(0);
                                // whoever is not a superuser can only add to groups they belong to
                                let may = root || ints(&before["groups"]).contains(&gid) || ints(&me["groups"]).contains(&gid);
                                off(switch(&format!("group{gid}"), s(g, "name"), "", mine.contains(&gid)), !may)
                            })
                            .collect();
                        out.push(block("Groups", l));
                    }
                    let mut l = vec![];
                    if root {
                        l.push(toggle(o, "is_superuser", "Superuser", "May do everything"));
                    }
                    l.push(toggle(o, "is_active", "Active", "Can sign in"));
                    out.push(block("", l));
                    if id.is_some() && touch {
                        let mut l = vec![];
                        if before["is_mfa_enabled"] == true && root {
                            l.push(button("mfa", "Turn off two-factor authentication"));
                        }
                        if c.can("delete_user") {
                            l.push(danger("delete", "Delete user"));
                        }
                        if !l.is_empty() {
                            out.push(block("", l));
                        }
                    }
                    out
                }
            })
            .act(move |c, o, k, v| match k {
                "preset" => {
                    // nobody can hand out what they do not have themselves
                    let may: Vec<usize> = (0..3).filter(|i| preset(*i).iter().all(|p| c.can(p))).collect();
                    let names: Vec<&str> = may.iter().map(|i| PRESETS[*i]).collect();
                    let o = o.clone();
                    c.choose_word("Permissions", &names, usize::MAX - 1, move |c, i| {
                        o.put("user_permissions", preset(may[i]));
                        c.draw_board();
                    });
                }
                "perms" => {
                    let mine = ints(&o.get("groups"));
                    let inherited = (groups.iter())
                        .filter(|g| mine.contains(&g["id"].as_i64().unwrap_or(0)))
                        .flat_map(|g| words(&g["permissions"]))
                        .collect();
                    let o2 = o.clone();
                    c.open_perms(words(&o.get("user_permissions")), words(&before["user_permissions"]), inherited, move |l| o2.put("user_permissions", l));
                }
                "mfa" => {
                    let (Some(id), o) = (id, o.clone()) else { return };
                    c.ask("Turn off two-factor authentication?", "They can set it up again after signing in.", "Turn off", true, move |c| {
                        c.work(&o, move |c| c.call("POST", &format!("/api/users/{id}/deactivate_totp/"), None), |c, _| c.close_board())
                    });
                }
                "delete" => {
                    let (Some(id), o) = (id, o.clone()) else { return };
                    c.ask(&format!("Delete user {}?", o.text("username")), "Their documents stay.", "Delete", true, move |c| {
                        c.work(&o, move |c| c.call("DELETE", &format!("/api/users/{id}/"), None), |c, _| c.close_board())
                    });
                }
                "save" => {
                    let mut b = o.form.borrow().clone();
                    if let Some(m) = b.as_object_mut() {
                        m.retain(|k, _| !k.starts_with("group") || k == "groups");
                        if m["password"] == "" {
                            if id.is_none() {
                                return c.complain(o, "A new user needs a password.");
                            }
                            m.remove("password");
                        }
                        if !root {
                            m.remove("is_superuser");
                        }
                        // what somebody else changed meanwhile stays
                        if id.is_some() {
                            m.retain(|k, v| match k.as_str() {
                                "user_permissions" => words(&before[k]) != words(v),
                                "groups" => ints(&before[k]) != ints(v),
                                _ => before[k] != *v,
                            });
                        }
                    }
                    if o.text("username").trim().is_empty() {
                        return c.complain(o, "It needs a username.");
                    }
                    c.work(
                        o,
                        move |c| match id {
                            Some(id) => c.call("PATCH", &format!("/api/users/{id}/"), Some(&b)),
                            None => c.call("POST", "/api/users/", Some(&b)),
                        },
                        |c, _| {
                            c.close_board();
                            c.toast("Saved.");
                        },
                    );
                }
                k => {
                    if let Some(gid) = k.strip_prefix("set:group").and_then(|g| g.parse::<i64>().ok()) {
                        let mut l = ints(&o.get("groups"));
                        l.retain(|g| *g != gid);
                        if v == "1" {
                            l.push(gid);
                        }
                        l.sort_unstable();
                        o.put("groups", l);
                        o.form.borrow_mut().as_object_mut().map(|m| m.remove(&format!("group{gid}")));
                    }
                }
            });
        let may = self.can(if id.is_some() {
            "change_user"
        } else {
            "add_user"
        });
        if may && touch {
            b = b.save("Save");
        }
        self.open_board(b);
    }

    fn open_group(self: &Rc<Self>, g: Value) {
        let id = g["id"].as_i64();
        let before = words(&g["permissions"]);
        let mut b = Board::new(if id.is_some() { "Edit group" } else { "New group" })
            .form(move |_| json!({"name": s(&g, "name"), "permissions": words(&g["permissions"])}))
            .view(move |c, o| {
                let n = words(&o.get("permissions")).len();
                let mut out = vec![
                    block("", vec![field(o, "name", "Name", "")]),
                    block("Permissions", vec![
                        note(&format!("{} chosen. Every member gets them. Members are chosen when editing a user.", count(n, "permission"))),
                        button("perms", "Choose permissions"),
                    ]),
                ];
                if id.is_some() && c.can("delete_group") {
                    out.push(block("", vec![danger("delete", "Delete group")]));
                }
                out
            })
            .act(move |c, o, k, _| match k {
                "perms" => {
                    let o2 = o.clone();
                    c.open_perms(words(&o.get("permissions")), before.clone(), vec![], move |l| o2.put("permissions", l));
                }
                "delete" => {
                    let (Some(id), o) = (id, o.clone()) else { return };
                    c.ask("Delete this group?", "Its members lose the permissions they have through it.", "Delete", true, move |c| {
                        c.work(&o, move |c| c.call("DELETE", &format!("/api/groups/{id}/"), None), |c, _| c.close_board())
                    });
                }
                "save" => {
                    let name = o.text("name").trim().to_string();
                    if name.is_empty() {
                        return c.complain(o, "It needs a name.");
                    }
                    let b = json!({"name": name, "permissions": o.get("permissions")});
                    c.work(
                        o,
                        move |c| match id {
                            Some(id) => c.call("PATCH", &format!("/api/groups/{id}/"), Some(&b)),
                            None => c.call("POST", "/api/groups/", Some(&b)),
                        },
                        |c, _| {
                            c.close_board();
                            c.toast("Saved.");
                        },
                    );
                }
                _ => {}
            });
        if self.can(if id.is_some() {
            "change_group"
        } else {
            "add_group"
        }) {
            b = b.save("Save");
        }
        self.open_board(b);
    }

    /// Every single permission. `before`: what it has now, which may stay although the account could not give it.
    fn open_perms(
        self: &Rc<Self>,
        now: Vec<String>,
        before: Vec<String>,
        inherited: Vec<String>,
        done: impl Fn(Vec<String>) + 'static,
    ) {
        self.open_board(
            Board::new("Permissions")
                .form(move |_| json!({"l": now}))
                .view(move |c, o| {
                    let l = words(&o.get("l"));
                    (SUBJECTS.iter())
                        .map(|(m, name)| {
                            let cells = (ACTIONS.iter())
                                .map(|a| {
                                    let p = format!("{a}_{m}");
                                    let group = inherited.contains(&p);
                                    let may = !group && (c.can(&p) || before.contains(&p));
                                    let hint = if group { "Given by a group" } else { "" };
                                    let mut t = a.to_string();
                                    t[..1].make_ascii_uppercase();
                                    off(
                                        switch(
                                            &p,
                                            &format!("{t} {}", name.to_lowercase()),
                                            hint,
                                            group || l.contains(&p),
                                        ),
                                        !may,
                                    )
                                })
                                .collect();
                            block(name, cells)
                        })
                        .collect()
                })
                .act(move |_, o, k, v| {
                    let Some(p) = k.strip_prefix("set:") else {
                        return;
                    };
                    let mut l = words(&o.get("l"));
                    l.retain(|x| x != p);
                    if v == "1" {
                        l.push(p.into());
                    }
                    done(l.clone());
                    *o.form.borrow_mut() = json!({"l": l});
                }),
        );
    }

    // ---- the server's own backup ----

    fn open_server_backup(self: &Rc<Self>) {
        self.open_board(
            Board::new("Server backup")
                .load(|c| {
                    let mut v = c.get("/api/backup/", &[])?;
                    v["runs"] = c.get("/api/backup/runs/", &[])?;
                    v["files"] = c.get("/api/backup/local/", &[])?;
                    Ok(v)
                })
                .busy(|v| v["running"] == true || v["runs"][0]["status"] == "running")
                .view(|c, o| {
                    let d = o.data.borrow();
                    let set = &d["settings"];
                    let when = if set["schedule"]["enabled"] == true {
                        let days: Vec<&str> = ints(&set["schedule"]["weekdays"]).iter().filter_map(|i| DAYS.get(*i as usize).copied()).collect();
                        let days = if days.is_empty() { "every day".to_string() } else { format!("on {}", days.join(", ")) };
                        format!("It runs at {} {days}.", s(&set["schedule"], "time"))
                    } else {
                        "It does not run by itself yet.".into()
                    };
                    let running = d["running"] == true;
                    let i = c.icons();
                    let mut out = vec![block("", vec![
                        note(&format!("A backup is a consistent snapshot of the database and all document files. {when}")),
                        off(primary("run", if running { "Backup running…" } else { "Back up now" }), running),
                        off(button("run-local", "Local archive only"), running || set["local"]["enabled"] != true),
                        off(button("run-pbs", "Proxmox only"), running || set["pbs"]["enabled"] != true),
                        c.nav("settings", i.get_settings(), "Settings", "Schedule, local archives, Proxmox, encryption"),
                        c.nav("restore", i.get_sync(), "Restore", "How to get everything back"),
                    ])];
                    let mut l = vec![];
                    for r in rows(&d["runs"]).iter().take(8) {
                        let mut t = vec![format!("{} ({})", s(r, "status"), s(r, "trigger"))];
                        if !s(r, "error").is_empty() {
                            t.push(s(r, "error").into());
                        }
                        for x in rows(&r["targets"]) {
                            let name = if s(&x, "target") == "pbs" { "Proxmox" } else { "Local" };
                            let mut m = if x["ok"] == true {
                                let what = if s(&x, "file").is_empty() { s(&x, "snapshot") } else { s(&x, "file") };
                                format!("{name}: {what}")
                            } else {
                                format!("{name}: {}", s(&x, "error"))
                            };
                            if x["size"].as_u64().is_some_and(|n| n > 0) {
                                m += &format!(", {}", size(&x["size"]));
                            }
                            for (k, w) in [("encrypted", "encrypted"), ("verified", "verified")] {
                                if x[k] == true {
                                    m += &format!(", {w}");
                                }
                            }
                            if !s(&x, "prune_error").is_empty() {
                                m += &format!(". {}", s(&x, "prune_error"));
                            }
                            t.push(m);
                        }
                        l.push(fact(&util::nice_time(s(r, "started")), &t.join("\n")));
                    }
                    if l.is_empty() {
                        l.push(note("No backup has run yet."));
                    }
                    out.push(block("Last runs", l));
                    let files = rows(&d["files"]);
                    if files.is_empty() {
                        out.push(block("Local archives", vec![note("No archives yet.")]));
                    }
                    for f in files {
                        let n = s(&f, "name");
                        let lock = if f["encrypted"] == true { ", encrypted" } else { "" };
                        out.push(block("", vec![
                            text(n),
                            note(&format!("{}, {}{lock}", util::nice_time(s(&f, "modified")), size(&f["size"]))),
                            with_value(button("verify", "Verify"), n),
                            with_value(button("get", "Save on this phone"), n),
                            with_value(danger("delete", "Delete"), n),
                        ]));
                    }
                    out
                })
                .act(|c, o, k, v| {
                    let name = v.to_string();
                    match k {
                        "run" | "run-local" | "run-pbs" => {
                            let b = match k {
                                "run-local" => json!({"target": "local"}),
                                "run-pbs" => json!({"target": "pbs"}),
                                _ => json!({}),
                            };
                            c.work(o, move |c| {
                                c.call("POST", "/api/backup/run/", Some(&b))?;
                                // until it says that it runs
                                std::thread::sleep(Duration::from_millis(800));
                                Ok(())
                            }, |c, _| {
                                c.toast("The backup has started.");
                                c.reload_board();
                            });
                        }
                        "settings" => c.open_backup_settings(o.data.borrow().clone()),
                        "restore" => c.open_restore_help(&o.data.borrow()["settings"]["pbs"]),
                        "verify" => c.work(o, move |c| c.call("POST", &format!("/api/backup/local/{name}/verify/"), Some(&json!({}))), |c, r| {
                            c.toast(&if r["ok"] == true {
                                format!("Verified: {} files, {} documents.", r["files_checked"], r["documents"])
                            } else {
                                format!("Problems: {}", words(&r["problems"]).join("; "))
                            });
                        }),
                        "get" => c.save_from_server(format!("/api/backup/local/{name}/download/"), None, &name),
                        "delete" => {
                            let o = o.clone();
                            c.ask("Delete this archive?", &name.clone(), "Delete", true, move |c| {
                                c.work(&o, move |c| c.call("DELETE", &format!("/api/backup/local/{name}/"), None), |c, _| c.reload_board())
                            });
                        }
                        _ => {}
                    }
                }),
        );
    }

    fn open_backup_settings(self: &Rc<Self>, v: Value) {
        let flat = |v: &Value| {
            let (a, l, p) = (
                &v["settings"]["schedule"],
                &v["settings"]["local"],
                &v["settings"]["pbs"],
            );
            let mut f = json!({"auto": a["enabled"] == true, "time": s(a, "time"), "days": ints(&a["weekdays"]),
                "local": l["enabled"] == true, "dir": s(l, "dir"), "keep": l["keep_last"].to_string(), "thumbs": l["include_thumbnails"] == true,
                "passphrase": "", "pbs": p["enabled"] == true, "repository": s(p, "repository"), "fingerprint": s(p, "fingerprint"),
                "password": "", "backup_id": s(p, "backup_id"), "namespace": s(p, "namespace"), "fast": p["change_detection"] == true,
                "encrypt": p["encrypt"] == true, "prune": p["prune"]["enabled"] == true});
            for (k, _) in KEEP {
                f[k] = p["prune"][k].to_string().into();
            }
            f
        };
        let o = self.open_board(
            Board::new("Backup settings")
                .form(move |_| flat(&v))
                .load(|c| c.get("/api/backup/", &[]))
                .save("Save")
                .view(|_, o| {
                    let d = o.data.borrow();
                    let set = |k: &str| d["secrets"][k] == true;
                    let days = ints(&o.get("days"));
                    let mut l = vec![toggle(o, "auto", "Run automatically", ""), exact(o, "time", "Time", "Of the server, like 02:30")];
                    for (i, n) in DAYS.iter().enumerate() {
                        l.push(switch(&format!("day{i}"), n, "", days.is_empty() || days.contains(&(i as i64))));
                    }
                    let mut out = vec![block("Schedule", l)];
                    let mut l = vec![
                        toggle(o, "local", "Write archives to a directory", ""),
                        exact(o, "dir", "Directory on the server", ""),
                        number(o, "keep", "Keep the newest", ""),
                        toggle(o, "thumbs", "Include thumbnails", ""),
                        secret(o, "passphrase", "Encryption passphrase", if set("local_passphrase_set") { "One is set. Leave this empty to keep it." } else { "Leave it empty for archives without encryption." }),
                    ];
                    if set("local_passphrase_set") {
                        l.push(button("drop-passphrase", "Remove the passphrase"));
                    }
                    l.push(note("Every archive is read back and verified after it is written."));
                    out.push(block("Local archives", l));
                    let mut l = vec![];
                    if d["pbs_client"].is_null() {
                        l.push(problem("proxmox-backup-client is not installed on the server, so this target cannot run."));
                    }
                    l.extend([
                        toggle(o, "pbs", "Back up to a Proxmox Backup Server", ""),
                        exact(o, "repository", "Repository", "Like backup@pbs@pbs.example.org:8007:datastore"),
                        exact(o, "fingerprint", "Certificate fingerprint (SHA-256)", "Copy it from the dashboard of the backup server. No other certificate is accepted."),
                        secret(o, "password", "Password or API token secret", if set("pbs_password_set") { "One is set. Leave this empty to keep it." } else { "" }),
                    ]);
                    if set("pbs_password_set") {
                        l.push(button("drop-password", "Remove the password"));
                    }
                    l.extend([
                        exact(o, "backup_id", "Backup ID", ""),
                        exact(o, "namespace", "Namespace (optional)", ""),
                        toggle(o, "fast", "Fast incremental backups", "Skips unchanged files by their metadata"),
                        button("test", "Test connection"),
                        button("snapshots", "List snapshots"),
                    ]);
                    out.push(block("Proxmox Backup Server", l));
                    let mut l = vec![toggle(o, "encrypt", "Encrypt before they leave the server", "With a Proxmox key")];
                    if d["pbs_key"]["exists"] == true {
                        let f: String = s(&d["pbs_key"], "fingerprint").chars().take(23).collect();
                        l.push(fact("Key", &format!("{f}…, created {}", util::nice_date(s(&d["pbs_key"], "created")))));
                        l.push(button("key-save", "Save the key on this phone"));
                        l.push(danger("key-delete", "Delete the key"));
                    } else {
                        l.push(button("key-create", "Create a key"));
                        l.push(button("key-import", "Import a key"));
                    }
                    l.push(note("Without this key encrypted snapshots are unreadable, even for you. Keep a copy outside the server."));
                    out.push(block("Encryption for Proxmox", l));
                    let mut l = vec![toggle(o, "prune", "Prune old snapshots after each backup", "Needs the privilege Datastore.Prune")];
                    if o.on("prune") {
                        l.extend(KEEP.iter().map(|(k, n)| number(o, k, n, "")));
                    }
                    out.push(block("Retention for Proxmox", l));
                    out
                })
                .act(|c, o, k, v| match k {
                    "test" => {
                        let (pw, pbs) = (o.text("password"), json!({"repository": o.text("repository"), "fingerprint": o.text("fingerprint").trim()}));
                        c.work(o, move |c| {
                            // a password typed here is stored first, so that the test uses what a real backup would
                            if !pw.is_empty() {
                                c.call("PATCH", "/api/backup/", Some(&json!({"secrets": {"pbs_password": pw}})))?;
                            }
                            c.call("POST", "/api/backup/pbs/test/", Some(&json!({"pbs": pbs})))
                        }, |c, r| c.tell("Connection", &if r["ok"] == true {
                            format!("Connected ({}); {} snapshots under this backup ID.", s(&r["details"], "client"), r["details"]["snapshots"])
                        } else {
                            s(&r, "error").to_string()
                        }));
                    }
                    "snapshots" => c.open_snapshots(),
                    "drop-password" | "drop-passphrase" => {
                        let key = if k == "drop-password" { "pbs_password" } else { "local_passphrase" };
                        let text = if k == "drop-password" { "Backups to Proxmox need it." } else { "Without the passphrase existing encrypted archives cannot be opened." };
                        let o = o.clone();
                        c.ask("Remove it from the server?", text, "Remove", true, move |c| {
                            c.work(&o, move |c| c.call("PATCH", "/api/backup/", Some(&json!({"secrets": {key: null}}))), |c, _| c.reload_board())
                        });
                    }
                    "key-create" => c.key_action(o, json!({"action": "create"})),
                    "key-import" => c.open_key_import(),
                    "key-delete" => {
                        let o = o.clone();
                        c.ask("Delete the key from the server?", "Encrypted snapshots can only be restored if you saved the key elsewhere.", "Delete", true, move |c| c.key_action(&o, json!({"action": "delete"})));
                    }
                    "key-save" => c.save_from_server("/api/backup/pbs/key/download/".into(), None, "whitepaper-pbs-encryption-key.json"),
                    "save" => {
                        let n = |k: &str| o.text(k).trim().parse::<i64>().ok().filter(|n| *n >= 0);
                        let Some(keep) = n("keep").filter(|n| *n > 0) else {
                            return c.complain(o, "How many archives to keep must be a number from 1.");
                        };
                        let mut prune = json!({"enabled": o.on("prune")});
                        for (k, name) in KEEP {
                            let Some(v) = n(k) else {
                                return c.complain(o, &format!("“{name}” must be a number."));
                            };
                            prune[k] = v.into();
                        }
                        let mut b = json!({"settings": {
                            "schedule": {"enabled": o.on("auto"), "time": o.text("time").trim(), "weekdays": o.get("days")},
                            "local": {"enabled": o.on("local"), "dir": o.text("dir").trim(), "keep_last": keep, "include_thumbnails": o.on("thumbs")},
                            "pbs": {"enabled": o.on("pbs"), "repository": o.text("repository").trim(), "namespace": o.text("namespace").trim(), "backup_id": o.text("backup_id").trim(),
                                "fingerprint": o.text("fingerprint").trim(), "encrypt": o.on("encrypt"), "change_detection": o.on("fast"), "prune": prune},
                        }, "secrets": {}});
                        for (field, key) in [("password", "pbs_password"), ("passphrase", "local_passphrase")] {
                            if !o.text(field).is_empty() {
                                b["secrets"][key] = o.get(field);
                            }
                        }
                        c.work(o, move |c| c.call("PATCH", "/api/backup/", Some(&b)), |c, _| {
                            c.close_board();
                            c.toast("Saved.");
                        });
                    }
                    k => {
                        let Some(day) = k.strip_prefix("set:day").and_then(|d| d.parse::<i64>().ok()) else { return };
                        let mut l = ints(&o.get("days"));
                        if l.is_empty() {
                            l = (0..7).collect();
                        }
                        l.retain(|d| *d != day);
                        if v == "1" {
                            l.push(day);
                        }
                        l.sort_unstable();
                        o.form.borrow_mut().as_object_mut().map(|m| m.remove(&format!("day{day}")));
                        if l.is_empty() {
                            // an empty list means every day, so the last one cannot be switched off
                            return c.toast("Choose at least one day, or turn off “Run automatically”.");
                        }
                        o.put("days", if l.len() == 7 { json!([]) } else { json!(l) });
                    }
                }),
        );
        o.settled();
    }

    /// What was typed on the page below stays, see `reload_board`.
    fn open_key_import(self: &Rc<Self>) {
        self.open_board(
            Board::new("Import a key")
                .form(|_| json!({"key": ""}))
                .save("Import")
                .view(|_, o| {
                    vec![block(
                        "",
                        vec![area(
                            o,
                            "key",
                            "Content of the key file",
                            "{\"kdf\": null, \"data\": \"…\", \"fingerprint\": \"…\"}",
                            5,
                        )],
                    )]
                })
                .act(|c, o, k, _| {
                    if k != "save" {
                        return;
                    }
                    let b = json!({"action": "import", "key": o.text("key")});
                    c.work(
                        o,
                        move |c| c.call("POST", "/api/backup/pbs/key/", Some(&b)),
                        |c, _| {
                            c.close_board();
                            c.toast("The key was imported.");
                        },
                    );
                }),
        );
    }

    fn key_action(self: &Rc<Self>, o: &Rc<Open>, b: Value) {
        self.work(o, move |c| c.call("POST", "/api/backup/pbs/key/", Some(&b)), |c, r| {
            c.reload_board();
            if r["key"].is_string() {
                c.save_from_server("/api/backup/pbs/key/download/".into(), None, "whitepaper-pbs-encryption-key.json");
                c.tell("Keep this key", "Snapshots encrypted with it cannot be restored without it. Save the file in a safe place outside the server.");
            }
        });
    }

    fn open_snapshots(self: &Rc<Self>) {
        self.open_board(
            Board::new("Snapshots")
                .load(|c| c.get("/api/backup/pbs/snapshots/", &[]))
                .view(|_, o| {
                    let mut l: Vec<Cell> = (rows(&o.data.borrow()).iter())
                        .map(|x| {
                            fact(
                                s(x, "snapshot"),
                                &format!(
                                    "{}, {}",
                                    size(&x["size"]),
                                    if x["encrypted"] == true {
                                        "encrypted"
                                    } else {
                                        "not encrypted"
                                    }
                                ),
                            )
                        })
                        .collect();
                    if l.is_empty() {
                        l.push(note("No snapshots."));
                    }
                    vec![block("", l)]
                }),
        );
    }

    fn open_restore_help(self: &Rc<Self>, pbs: &Value) {
        let or = |k: &str, d: &str| {
            if s(pbs, k).is_empty() {
                d.to_string()
            } else {
                s(pbs, k).to_string()
            }
        };
        let (id, repo, print) = (
            or("backup_id", "whitepaper"),
            or("repository", "user@pbs@host:datastore"),
            or("fingerprint", "<fingerprint>"),
        );
        self.open_board(Board::new("Restore").view(move |_, _| {
            vec![
                block("", vec![note("Restoring is done in a terminal on the server while whitepaper is stopped, so that a backup can never overwrite a running system. Restore into an empty directory, then start whitepaper there.")]),
                block("From a local archive", vec![code("whitepaper restore --from whitepaper-backup-….tar.zst[.age] --to /restore"), note("For the passphrase: PAPERLESS_BACKUP_PASSPHRASE or --passphrase-file")]),
                block("From Proxmox Backup Server", vec![code(&format!("PAPERLESS_BACKUP_PBS_PASSWORD=… whitepaper restore --pbs-snapshot host/{id}/2026-01-01T02:30:00Z --repository {repo} --fingerprint {print} [--keyfile whitepaper-pbs-encryption-key.json] --to /restore"))]),
                block("Then", vec![code("PAPERLESS_DATA_DIR=/restore/data PAPERLESS_MEDIA_ROOT=/restore/media whitepaper serve")]),
            ]
        }));
    }

    // ---- settings of the server ----

    fn open_config(self: &Rc<Self>) {
        self.open_board(
            Board::new("Server settings")
                .load(|c| c.get("/api/config/1/", &[]))
                .form(|v| json!({"app_title": s(v, "app_title"), "filename_format": chosen(v, "filename_format"),
                    "empty_trash_delay": typed(&chosen(v, "empty_trash_delay"))}))
                .view(|c, o| {
                    let d = o.data.borrow();
                    let env = |k: &str| (!d[k].is_null() && d[k] != "").then(|| button(&format!("back:{k}"), "Back to the server's own"));
                    let mode = chosen(&d, "mode");
                    let mode = MODES.iter().find(|m| mode == m.0).unwrap_or(&MODES[0]).1;
                    let langs = chosen(&d, "language").as_str().unwrap_or("").to_string();
                    let langs: Vec<&str> = langs.split('+').filter(|l| !l.is_empty()).collect();
                    let mut ocr = vec![];
                    if d["ocr_languages"].is_null() {
                        ocr.push(problem("Tesseract is not installed on this server, so no text is read."));
                    }
                    ocr.push(c.choose("mode", "Read", mode, false));
                    ocr.extend(env("mode"));
                    let mut all = words(&d["ocr_languages"]);
                    all.retain(|l| !langs.contains(&l.as_str()));
                    ocr.push(note("Languages. Each one more makes reading slower, so choose only those your documents are in."));
                    for l in langs.iter().copied().chain(all.iter().map(String::as_str)) {
                        let on = langs.contains(&l);
                        ocr.push(off(switch(&format!("lang:{l}"), language(l), "", on), on && langs.len() == 1));
                    }
                    ocr.extend(env("language"));
                    let mut names = vec![
                        note("How files are named and sorted into folders on the server. Empty: by number. Documents there already are renamed when they are changed next; a storage path goes before this."),
                        exact(o, "filename_format", "Template", "Like {{ created_year }}/{{ correspondent }}/{{ title }}"),
                        button("example", "What would the newest document be called?"),
                        primary("keep:filename_format", "Save file names"),
                    ];
                    names.extend(env("filename_format"));
                    let recursive = chosen(&d, "consumer_recursive") == json!(true);
                    let mut trash = vec![number(o, "empty_trash_delay", "Delete for good after", "Days from when a document was moved to the trash"), primary("keep:empty_trash_delay", "Save days")];
                    trash.extend(env("empty_trash_delay"));
                    vec![
                        block("", vec![note("For everybody who uses this server, at once and without a restart. What you set here goes before the environment variables it was started with.")]),
                        block("Name", vec![field(o, "app_title", "Name of this archive", "In the menu of the web page"), primary("keep:app_title", "Save name")]),
                        block("Reading text (OCR)", ocr),
                        block("File names", names),
                        block("Watched folder", vec![
                            note(s(&d["environment"], "consumption_dir")),
                            switch("consumer_recursive", "Look into folders inside it as well", "", recursive),
                            off(switch("consumer_subdirs_as_tags", "Folders become tags", "A file in “house/tax” gets the tags “house” and “tax”.", chosen(&d, "consumer_subdirs_as_tags") == json!(true)), !recursive),
                        ]),
                        block("Trash", trash),
                    ]
                })
                .act(|c, o, k, v| {
                    let save = |b: Value| {
                        c.work(o, move |c| c.call("PATCH", "/api/config/1/", Some(&b)), |c, _| {
                            c.toast("Saved.");
                            if let Some(o) = c.board() {
                                o.settled();
                            }
                            c.reload_board();
                        })
                    };
                    match k {
                        "mode" => {
                            let now = chosen(&o.data.borrow(), "mode");
                            let at = MODES.iter().position(|m| now == m.0).unwrap_or(0);
                            let names: Vec<&str> = MODES.iter().map(|m| m.1).collect();
                            let o = o.clone();
                            c.choose_word("Read text", &names, at, move |c, i| {
                                let b = json!({"mode": MODES[i].0});
                                c.work(&o, move |c| c.call("PATCH", "/api/config/1/", Some(&b)), |c, _| c.reload_board());
                            });
                        }
                        "example" => {
                            let t = o.text("filename_format");
                            c.work(o, move |c| {
                                let newest = c.get("/api/documents/", &[("ordering", "-added".into()), ("page_size", "1".into()), ("fields", "id".into())])?;
                                let id = newest["results"][0]["id"].clone();
                                c.call("POST", "/api/storage_paths/test/", Some(&json!({"path": t, "document": id})))
                            }, |c, v| c.tell("The newest document would be", v.as_str().unwrap_or("There is no document yet.")));
                        }
                        "keep:app_title" => save(json!({"app_title": non_empty(&o.text("app_title"))})),
                        "keep:filename_format" => save(json!({"filename_format": non_empty(&o.text("filename_format"))})),
                        "keep:empty_trash_delay" => match o.text("empty_trash_delay").trim().parse::<i64>() {
                            Ok(n) if (1..=36500).contains(&n) => save(json!({"empty_trash_delay": n})),
                            _ => c.complain(o, "Enter a number of days from 1 to 36500."),
                        },
                        "set:consumer_recursive" | "set:consumer_subdirs_as_tags" => save(json!({&k[4..]: v == "1"})),
                        k => {
                            if let Some(l) = k.strip_prefix("set:lang:") {
                                let now = chosen(&o.data.borrow(), "language").as_str().unwrap_or("").to_string();
                                let mut all: Vec<&str> = now.split('+').filter(|x| !x.is_empty() && *x != l).collect();
                                if v == "1" {
                                    all.push(l);
                                }
                                save(json!({"language": all.join("+")}));
                            } else if let Some(k) = k.strip_prefix("back:") {
                                save(json!({k: null}));
                            }
                        }
                    }
                }),
        );
    }

    // ---- state and numbers ----

    fn open_status(self: &Rc<Self>) {
        let (admin, tasks) = (self.is_admin(), self.can("view_paperlesstask"));
        self.open_board(
            Board::new("State and numbers")
                .load(move |c| {
                    let mut v = json!({"numbers": c.get("/api/statistics/", &[])?});
                    if admin {
                        v["status"] = c.get("/api/status/", &[])?;
                    }
                    if tasks {
                        v["tasks"] = c.get("/api/tasks/status_counts/", &[("acknowledged", "false".into())])?;
                    }
                    Ok(v)
                })
                .view(|_, o| {
                    let d = o.data.borrow();
                    let (n, st, t) = (&d["numbers"], &d["status"], &d["tasks"]);
                    let mut out = vec![];
                    if !st.is_null() {
                        let (all, free) = (st["storage"]["total"].as_u64().unwrap_or(0), st["storage"]["available"].as_u64().unwrap_or(0));
                        let mut l = vec![
                            fact("Version", &format!("{} (speaks the API of paperless-ngx {})", s(st, "whitepaper_version"), s(st, "pngx_version"))),
                            fact("Database", &match s(&st["database"], "error") {
                                "" => format!("{}, {}, schema {}", s(&st["database"], "status"), s(&st["database"], "url"), s(&st["database"]["migration_status"], "latest_migration")),
                                e => format!("{}: {e}", s(&st["database"], "status")),
                            }),
                        ];
                        if all > 0 {
                            l.push(progress(&format!("Storage: {} free of {}", util::human_size(free), util::human_size(all)), all - free.min(all), all));
                            if free * 10 < all {
                                l.push(problem("The storage is almost full."));
                            }
                        }
                        l.push(fact("Automatic matching", &match s(&st["tasks"], "classifier_last_trained") {
                            "" => "Has not learned anything yet. It needs documents with tags, correspondents or types set to “Auto”.".to_string(),
                            t => format!("Learned from your documents {}", util::nice_time(t)),
                        }));
                        out.push(block("The server", l));
                    }
                    if !t.is_null() {
                        out.push(block("Tasks", vec![
                            text(&format!("{} running or waiting, {} failed or refused.", t["in_progress"], t["needs_attention"])),
                            button("tasks", "Show tasks"),
                        ]));
                    }
                    let mut l = vec![];
                    for (k, name) in [("documents_total", "Documents"), ("documents_inbox", "In the inbox"), ("tag_count", "Tags"), ("correspondent_count", "Correspondents"), ("document_type_count", "Document types"), ("character_count", "Characters of text")] {
                        if !n[k].is_null() {
                            l.push(fact(name, &n[k].to_string()));
                        }
                    }
                    out.push(block("In the archive", l));
                    let files: Vec<Cell> = (rows(&n["document_file_type_counts"]).iter())
                        .map(|f| fact(s(f, "mime_type"), &f["mime_type_count"].to_string()))
                        .collect();
                    if !files.is_empty() {
                        out.push(block("Files", files));
                    }
                    out
                })
                .act(|c, _, k, _| {
                    if k == "tasks" {
                        c.close_boards();
                        c.go(Page::Tasks);
                    }
                }),
        );
    }

    // ---- moving in from paperless-ngx ----

    fn open_import(self: &Rc<Self>) {
        self.open_board(
            Board::new("Import")
                .load(|c| c.get("/api/import/", &[]))
                .busy(|v| matches!(s(v, "state"), "checking" | "importing"))
                .form(|_| json!({"force": false}))
                .view(|c, o| {
                    let j = o.data.borrow();
                    if c.sending.get().is_some() {
                        let (got, all) = c.sending.get().unwrap_or_default();
                        return vec![block("", vec![
                            progress(&format!("Sending: {} of {}", util::human_size(got), util::human_size(all)), got, all),
                            note("Keep the app open until everything is sent."),
                            button("stop", "Cancel"),
                        ])];
                    }
                    match (s(&j, "state"), &j["summary"], &j["report"]) {
                        ("checking" | "importing", ..) => {
                            let what = match s(&j, "step") {
                                "unpack" => "Unpacking the files",
                                "verify" => "Checking the files",
                                "copy" => "Copying the files",
                                "import" => "Importing the documents",
                                "index" => "Making the documents searchable",
                                _ => "Working",
                            };
                            vec![block("", vec![progress(what, j["done"].as_u64().unwrap_or(0), j["total"].as_u64().unwrap_or(0)), note("This goes on when you close the page.")])]
                        }
                        ("ready", sum, _) if sum.is_object() => ready(&j, sum, o),
                        ("done", _, r) if r.is_object() => finished(r),
                        _ => {
                            let mut two = vec![];
                            if s(&j, "state") == "failed" {
                                two.push(problem(&format!("{} cannot be imported: {}", s(&j, "name"), s(&j, "error"))));
                            }
                            if s(&j, "state") == "uploading" {
                                two.push(note(&format!("{} of {} arrived before the connection was lost. Choose the same file to go on from there.", size(&j["received"]), s(&j, "name"))));
                            }
                            two.push(primary("pick", "Choose ZIP file"));
                            two.push(note("You see what is in it before anything is imported."));
                            vec![
                                block("", vec![note("Everything comes along: documents with their files and text, labels, custom fields, notes, saved views, share links, accounts and permissions. Nothing that is here already is changed.")]),
                                block("1. Export", vec![note("Run this where paperless-ngx runs. The ZIP file is then in its export folder; bring it to this phone."), code(EXPORT), button("copy", "Send or copy")]),
                                block("2. Choose the ZIP file", two),
                            ]
                        }
                    }
                })
                .act(|c, o, k, _| match k {
                    "copy" => c.send_text(EXPORT),
                    "pick" => c.ask_phone(|p| p.pick_import()),
                    "stop" => c.stop_sending.store(true, Ordering::Relaxed),
                    "discard" => c.work(o, |c| c.call("DELETE", "/api/import/", None), |c, _| c.reload_board()),
                    "import" => {
                        let b = json!({"force": o.on("force")});
                        c.work(o, move |c| c.call("POST", "/api/import/run/", Some(&b)), |c, _| c.reload_board());
                    }
                    "documents" => {
                        c.close_boards();
                        c.go(Page::Documents);
                        c.sync(true);
                    }
                    _ => {}
                }),
        );
    }

    /// The ZIP file was chosen: send it, in parts, straight from where it is.
    pub(super) fn send_import(self: &Rc<Self>, handle: String, name: String) {
        if self.sending.get().is_some() {
            return;
        }
        if !name.to_lowercase().ends_with(".zip") {
            return self.toast("Choose the one ZIP file of the export.");
        }
        self.sending.set(Some((0, 1)));
        self.stop_sending.store(false, Ordering::Relaxed);
        self.draw_board();
        let (e, phone, stop) = (
            self.engine.clone(),
            self.phone.clone(),
            self.stop_sending.clone(),
        );
        std::thread::spawn(wrap(
            move || {
                let mut f = phone.open_chosen(&handle, false)?;
                e.ask_home(|c| {
                    let r = send_archive(c, &mut f, &name, &stop);
                    if matches!(r, Err(NetError::Cancelled)) {
                        c.call("DELETE", "/api/import/", None)?;
                    }
                    r
                })
            },
            |c, r| {
                c.sending.set(None);
                match r {
                    Ok(_) | Err(NetError::Cancelled) => {}
                    Err(e) => c.toast(&e.to_string()),
                }
                if c.ui().get_page() == Page::Panel {
                    c.reload_board();
                }
            },
        ));
    }
    fn show_sent(&self, got: u64, all: u64) {
        self.sending.set(Some((got, all)));
        self.draw_board();
    }

    /// Something to read, with nothing to decide.
    pub(super) fn tell(self: &Rc<Self>, title: &str, t: &str) {
        self.dialog(title, t, "OK", false, false, |_, _| {});
        self.ui().set_dialog_cancel("".into());
    }

    // ---- tasks ----

    /// Everything that is finished leaves the list.
    pub(super) fn dismiss_tasks(self: &Rc<Self>) {
        self.ask_server(
            |c| {
                let q = [
                    ("acknowledged", "false".to_string()),
                    ("is_complete", "true".into()),
                ];
                let ids: Vec<i64> = (rows(&c.get("/api/tasks/", &q)?).iter())
                    .filter_map(|t| t["id"].as_i64())
                    .collect();
                c.call(
                    "POST",
                    "/api/tasks/acknowledge/",
                    Some(&json!({"tasks": ids})),
                )
            },
            |c, _| {
                if c.ui().get_page() == Page::Tasks {
                    c.opened(Page::Tasks);
                }
            },
        );
    }
}

/// What was set, else what the server was started with. Other clients may have stored an empty text.
fn chosen(v: &Value, k: &str) -> Value {
    match &v[k] {
        Value::Null => v["environment"][k].clone(),
        x if x == "" => v["environment"][k].clone(),
        x => x.clone(),
    }
}
fn typed(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}
fn non_empty(t: &str) -> Option<&str> {
    Some(t.trim()).filter(|t| !t.is_empty())
}

/// The languages most people have; for others their code has to do.
fn language(code: &str) -> &str {
    match code {
        "deu" => "German",
        "eng" => "English",
        "fra" => "French",
        "ita" => "Italian",
        "spa" => "Spanish",
        "por" => "Portuguese",
        "nld" => "Dutch",
        "pol" => "Polish",
        "ces" => "Czech",
        "slk" => "Slovak",
        "slv" => "Slovenian",
        "hrv" => "Croatian",
        "hun" => "Hungarian",
        "ron" => "Romanian",
        "tur" => "Turkish",
        "ukr" => "Ukrainian",
        "rus" => "Russian",
        "dan" => "Danish",
        "swe" => "Swedish",
        "nor" => "Norwegian",
        "fin" => "Finnish",
        c => c,
    }
}

fn ready(j: &Value, sum: &Value, o: &Open) -> Vec<crate::Block> {
    let here = sum["already_here"].as_u64().unwrap_or(0) as usize;
    let fresh = (sum["documents"].as_u64().unwrap_or(0) as usize).saturating_sub(here);
    let mut l = vec![];
    if !s(j, "error").is_empty() {
        l.push(problem(&format!(
            "The import failed and nothing was changed: {}",
            s(j, "error")
        )));
    }
    l.push(text(&format!(
        "{}{}",
        count(fresh, "new document"),
        if here > 0 {
            format!(
                ", {} already here (left as they are)",
                count(here, "document")
            )
        } else {
            String::new()
        }
    )));
    let with = listed(
        sum,
        &[
            ("tags", "tag"),
            ("correspondents", "correspondent"),
            ("document_types", "document type"),
            ("storage_paths", "storage path"),
            ("custom_fields", "custom field"),
            ("saved_views", "saved view"),
        ],
    );
    l.push(note(&format!(
        "With {with}. Those that exist here already are used, not doubled."
    )));
    let left: Vec<String> = (sum["not_imported"].as_object().into_iter().flatten())
        .map(|(k, n)| format!("{n} {k}"))
        .collect();
    for (t, names) in [
        (
            "New accounts, which sign in with their paperless-ngx password",
            words(&sum["new_users"]),
        ),
        (
            "Accounts that exist here and keep their password and permissions",
            words(&sum["kept_users"]),
        ),
        ("Not imported, because whitepaper has no such feature", left),
    ] {
        if !names.is_empty() {
            l.push(fact(t, &names.join(", ")));
        }
    }
    let bad = words(&sum["problems"]);
    if !bad.is_empty() {
        l.push(problem(&format!(
            "{} with the files. Make a new export if you can.",
            count(bad.len(), "problem")
        )));
        l.extend(bad.iter().take(20).map(|b| note(b)));
        l.push(toggle(
            o,
            "force",
            "Import anyway",
            "Damaged files as they are, documents with missing files not at all",
        ));
    }
    l.push(off(
        primary("import", "Import"),
        !bad.is_empty() && !o.on("force"),
    ));
    l.push(button("discard", "Discard"));
    vec![block(s(j, "name"), l)]
}

fn finished(r: &Value) -> Vec<crate::Block> {
    let n = |k: &str| r[k].as_u64().unwrap_or(0) as usize;
    let mut t = format!("{} imported", count(n("imported"), "document"));
    if n("already_here") > 0 {
        t += &format!(", {} already here", n("already_here"));
    }
    if n("renumbered") > 0 {
        t += &format!(
            ". {} got a new number because theirs was taken",
            count(n("renumbered"), "document")
        );
    }
    let mut l = vec![text(&format!("{t}."))];
    let users = words(&r["new_users"]);
    if !users.is_empty() {
        l.push(fact("New accounts", &users.join(", ")));
    }
    l.extend(words(&r["warnings"]).iter().take(100).map(|w| note(w)));
    l.push(note("Apps connect to the address of this server and sign in again with the same username and password."));
    l.push(primary("documents", "Show the documents"));
    l.push(button("discard", "Import another export"));
    vec![block("Import finished", l)]
}
