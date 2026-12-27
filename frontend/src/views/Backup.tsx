import { useEffect, useRef, useState } from "preact/hooks";
import { api, download, saveBlob } from "../api";
import { navigate, setGuard } from "../router";
import {
  attempt,
  copyText,
  errMsg,
  fmtBytes,
  fmtDate,
  fmtDateTime,
  Head,
  Link,
  Modal,
  Tabs,
  toast,
  Verbatim,
} from "../ui";

interface Retention {
  enabled: boolean;
  keep_last: number;
  keep_daily: number;
  keep_weekly: number;
  keep_monthly: number;
  keep_yearly: number;
}
interface Settings {
  schedule: { enabled: boolean; time: string; weekdays: number[] };
  local: { enabled: boolean; dir: string; keep_last: number; include_thumbnails: boolean };
  pbs: {
    enabled: boolean;
    repository: string;
    namespace: string;
    backup_id: string;
    fingerprint: string;
    encrypt: boolean;
    change_detection: boolean;
    prune: Retention;
  };
}
interface Overview {
  /** By the server's clock, whose time zone stands at the end. */
  next_run: string | null;
  server_time: string;
  settings: Settings;
  secrets: {
    pbs_password_set: boolean;
    local_passphrase_set: boolean;
    pbs_key_password_set: boolean;
    pbs_master_key_set: boolean;
  };
  pbs_key: { exists: boolean; fingerprint?: string; created?: string; password_protected?: boolean };
  pbs_client: string | null;
  running: boolean;
  last_run: Run | null;
}
interface Target {
  target: string;
  ok: boolean;
  error?: string;
  file?: string;
  size?: number;
  snapshot?: string;
  encrypted?: boolean;
  verified?: boolean;
  pruned?: boolean;
  prune_error?: string;
}
interface Run {
  id: number;
  started: string;
  finished: string | null;
  trigger: string;
  status: string;
  targets: Target[];
  error: string | null;
}
interface Archive {
  name: string;
  size: number;
  modified: string;
  encrypted: boolean;
}
interface Snapshot {
  snapshot: string;
  time: string;
  size: number;
  encrypted: boolean;
  key_fingerprint?: string;
}

/** "01:23 (UTC+01:00)": the server need not be in the time zone of whoever looks at it. */
const clock = (t: string) => `${t.slice(11, 16)} (UTC${t.endsWith("Z") ? "" : t.slice(-6).replace("+00:00", "")})`;

const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const TABS = [
  ["overview", "Overview"],
  ["settings", "Settings"],
  ["restore", "Restore"],
] as const;

const runClass = (status: string) =>
  `st ${({ success: "success", running: "started", partial: "partial" } as Record<string, string>)[status] ?? "failure"}`;

/** `part`: the tab, from the address (/backup/settings). */
export default function Backup({ part }: { part?: string }) {
  const tab = TABS.find(([k]) => k === part)?.[0] ?? "overview";
  const [ov, setOv] = useState<Overview>();
  const [runs, setRuns] = useState<Run[]>([]);
  const [files, setFiles] = useState<Archive[]>([]);
  const [snaps, setSnaps] = useState<Snapshot[] | null>(null);
  const [draft, setDraft] = useState<Settings>();
  const [secrets, setSecrets] = useState({ pbs_password: "", local_passphrase: "" });
  const [test, setTest] = useState<{
    ok: boolean;
    error?: string;
    details?: { snapshots: number; client: string };
  } | null>(null);
  const [keyModal, setKeyModal] = useState<string | null>(null);
  const [importing, setImporting] = useState("");
  const [again, setAgain] = useState("");
  /** The archive that is being read, which takes minutes for a large one. */
  const [verifying, setVerifying] = useState("");

  const load = async () => {
    const o = await api<Overview>("/api/backup/");
    setOv(o);
    setDraft((d) => d ?? o.settings);
    setRuns(await api<Run[]>("/api/backup/runs/"));
    setFiles(await api<Archive[]>("/api/backup/local/"));
  };
  useEffect(() => {
    load().catch((e) => toast(errMsg(e), true));
  }, []);
  // while a backup runs, keep refreshing
  useEffect(() => {
    if (!ov?.running && !runs.some((r) => r.status === "running")) return;
    const t = setInterval(() => load().catch(() => {}), 2500);
    return () => clearInterval(t);
  }, [ov?.running, runs[0]?.status]);

  const dirty = useRef(false);
  dirty.current =
    !!ov && !!draft && (JSON.stringify(draft) !== JSON.stringify(ov.settings) || Object.values(secrets).some(Boolean));
  useEffect(() => {
    // the tabs of this page keep what was entered
    setGuard((to) => !dirty.current || !!to?.startsWith("/backup") || confirm("Leave without saving the settings?"));
    const unload = (e: BeforeUnloadEvent) => {
      if (dirty.current) e.preventDefault();
    };
    addEventListener("beforeunload", unload);
    return () => {
      setGuard(null);
      removeEventListener("beforeunload", unload);
    };
  }, []);

  if (!ov || !draft) return <p class="muted">Loading…</p>;
  const s = draft;
  const set = (patch: Partial<Settings>) => setDraft({ ...s, ...patch });
  const setPbs = (p: Partial<Settings["pbs"]>) => set({ pbs: { ...s.pbs, ...p } });
  const setLocal = (p: Partial<Settings["local"]>) => set({ local: { ...s.local, ...p } });

  const save = async () => {
    // a slip would show only when the server is gone and the backup is needed
    if (secrets.local_passphrase && secrets.local_passphrase !== again) {
      toast("The two passphrases are not the same.", true);
      return;
    }
    try {
      const body: Record<string, unknown> = { settings: s };
      const sec: Record<string, string> = {};
      if (secrets.pbs_password) sec.pbs_password = secrets.pbs_password;
      if (secrets.local_passphrase) sec.local_passphrase = secrets.local_passphrase;
      if (Object.keys(sec).length) body.secrets = sec;
      const o = await api<Overview>("/api/backup/", { method: "PATCH", json: body });
      setOv(o);
      setDraft(o.settings);
      setSecrets({ pbs_password: "", local_passphrase: "" });
      setAgain("");
      toast("Backup settings saved");
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const clearSecret = async (k: "pbs_password" | "local_passphrase") => {
    if (k === "pbs_password" && !confirm("Remove the stored password from this server?")) return;
    if (
      k === "local_passphrase" &&
      !confirm(
        "Without the passphrase existing encrypted archives cannot be opened. Remove it from this server anyway?",
      )
    )
      return;
    await attempt(async () =>
      setOv(await api<Overview>("/api/backup/", { method: "PATCH", json: { secrets: { [k]: null } } })),
    );
  };
  const runNow = async (target?: string) => {
    try {
      await api("/api/backup/run/", { method: "POST", json: target ? { target } : {} });
      toast("Backup started");
      setTimeout(() => load().catch(() => {}), 800);
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const testPbs = () =>
    attempt(async () => {
      setTest(null);
      // a password typed into the form is stored first, so the test uses exactly what a real backup would use
      if (secrets.pbs_password) {
        setOv(
          await api<Overview>("/api/backup/", {
            method: "PATCH",
            json: { secrets: { pbs_password: secrets.pbs_password } },
          }),
        );
        setSecrets({ ...secrets, pbs_password: "" });
      }
      setTest(
        await api("/api/backup/pbs/test/", {
          method: "POST",
          json: { pbs: { repository: s.pbs.repository, fingerprint: s.pbs.fingerprint } },
        }),
      );
    });
  const listSnaps = async () => {
    try {
      setSnaps(await api<Snapshot[]>("/api/backup/pbs/snapshots/"));
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const keyAction = async (action: "create" | "import" | "delete", key?: string) => {
    try {
      const r = await api<{ key?: string }>("/api/backup/pbs/key/", { method: "POST", json: { action, key } });
      if (r.key) setKeyModal(r.key);
      setImporting("");
      await load();
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const verify = async (name: string) => {
    setVerifying(name);
    await attempt(async () => {
      const r = await api<{ ok: boolean; problems: string[]; files_checked?: number; documents?: number }>(
        `/api/backup/local/${encodeURIComponent(name)}/verify/`,
        { method: "POST", json: {} },
      );
      toast(
        r.ok ? `Verified: ${r.files_checked} files, ${r.documents} documents` : `Problems: ${r.problems.join("; ")}`,
        !r.ok,
      );
    });
    setVerifying("");
  };
  const del = (name: string) =>
    confirm(`Delete ${name}?`) &&
    attempt(async () => {
      await api(`/api/backup/local/${encodeURIComponent(name)}/`, { method: "DELETE" });
      await load();
    });

  return (
    <>
      <Head title="Backup">
        <button class="primary" disabled={ov.running} onClick={() => runNow()}>
          {ov.running ? "Backup running…" : "Back up now"}
        </button>
        <button disabled={ov.running || !ov.settings.local.enabled} onClick={() => runNow("local")}>
          Local only
        </button>
        <button disabled={ov.running || !ov.settings.pbs.enabled} onClick={() => runNow("pbs")}>
          Proxmox only
        </button>
      </Head>
      <Tabs label="Parts of this page" tabs={TABS} value={tab} onChange={(k) => navigate(`/backup/${k}`)} />

      {tab === "overview" && (
        <>
          <p class="muted">
            A backup is a consistent snapshot of the database and all document files.{" "}
            {ov.settings.schedule.enabled
              ? `It runs at ${ov.settings.schedule.time}${
                  ov.settings.schedule.weekdays.length
                    ? ` on ${ov.settings.schedule.weekdays.map((d) => DAYS[d]).join(", ")}`
                    : " every day"
                }.${ov.next_run ? ` Next: ${fmtDateTime(ov.next_run)}.` : ""}`
              : "It does not run by itself yet."}{" "}
            <Link href="/backup/settings">Change</Link>
          </p>
          <section class="part">
            <header>
              <h2>Last runs</h2>
            </header>
            {!runs.length && <p class="muted">No backup has run yet.</p>}
            {runs.length > 0 && (
              <div class="table">
                <table class="stack">
                  <thead>
                    <tr>
                      <th>Started</th>
                      <th>Trigger</th>
                      <th>Status</th>
                      <th>Details</th>
                    </tr>
                  </thead>
                  <tbody>
                    {runs.slice(0, 8).map((r) => (
                      <tr key={r.id}>
                        <td class="nowrap">{fmtDateTime(r.started)}</td>
                        <td data-label="Trigger">{r.trigger}</td>
                        <td data-label="Status">
                          <span class={runClass(r.status)}>{r.status}</span>
                        </td>
                        <td>
                          {r.error && <div class="err">{r.error}</div>}
                          {r.targets.map((t) => (
                            <div key={t.target}>
                              <b>{t.target === "pbs" ? "Proxmox" : "Local"}</b>:{" "}
                              {t.ok ? (t.file ?? t.snapshot) : <span class="err">{t.error}</span>}
                              {t.ok && t.size ? ` (${fmtBytes(t.size)})` : ""}
                              {t.encrypted && <span class="badge ok">encrypted</span>}
                              {t.verified && <span class="badge ok">verified</span>}
                              {t.prune_error && <div class="err">{t.prune_error}</div>}
                            </div>
                          ))}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </section>

          <section class="part">
            <header>
              <h2>Local archives</h2>
            </header>
            <div class="table">
              <table class="stack">
                <thead>
                  <tr>
                    <th>Archive</th>
                    <th>Size</th>
                    <th>Created</th>
                    <th>
                      <span class="sr">Actions</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {files.map((f) => (
                    <tr key={f.name}>
                      <td>
                        {f.name}
                        {f.encrypted && <span class="badge ok">encrypted</span>}
                      </td>
                      <td class="nowrap" data-label="Size">
                        {fmtBytes(f.size)}
                      </td>
                      <td class="nowrap" data-label="Created">
                        {fmtDateTime(f.modified)}
                      </td>
                      <td class="right">
                        <button disabled={!!verifying} onClick={() => verify(f.name)}>
                          {verifying === f.name ? "Verifying…" : "Verify"}
                        </button>{" "}
                        {/* the browser saves it as it comes: it may be larger than the memory */}
                        <a
                          class="button"
                          href={`/api/backup/local/${encodeURIComponent(f.name)}/download/`}
                          download={f.name}
                        >
                          Download
                        </a>{" "}
                        <button class="danger" onClick={() => del(f.name)}>
                          Delete
                        </button>
                      </td>
                    </tr>
                  ))}
                  {!files.length && (
                    <tr>
                      <td colspan={4} class="muted">
                        No archives yet.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          </section>
        </>
      )}
      {tab === "settings" && (
        <>
          <section class="card">
            <h2>Schedule</h2>
            <p class="muted">
              The server’s clock says {clock(ov.server_time)}. The variable <code>TZ</code>, for example{" "}
              <code>TZ=Europe/Vienna</code>, sets its time zone.
            </p>
            <label class="inline">
              <input
                type="checkbox"
                checked={s.schedule.enabled}
                onChange={(e) => set({ schedule: { ...s.schedule, enabled: (e.target as HTMLInputElement).checked } })}
              />
              Run automatically
            </label>
            <div class="row">
              <label>
                Time (by the server’s clock)
                <input
                  type="time"
                  value={s.schedule.time}
                  onInput={(e) => set({ schedule: { ...s.schedule, time: (e.target as HTMLInputElement).value } })}
                />
              </label>
              <div class="seg" role="group" aria-label="Days">
                {DAYS.map((d, i) => (
                  <button
                    type="button"
                    key={d}
                    aria-pressed={s.schedule.weekdays.length === 0 || s.schedule.weekdays.includes(i)}
                    onClick={() => {
                      const cur = s.schedule.weekdays.length ? s.schedule.weekdays : [0, 1, 2, 3, 4, 5, 6];
                      const next = cur.includes(i) ? cur.filter((x) => x !== i) : [...cur, i];
                      // an empty list means every day, so the last day cannot be switched off
                      if (!next.length) return toast("Choose at least one day, or turn off “Run automatically”.", true);
                      set({ schedule: { ...s.schedule, weekdays: next.length === 7 ? [] : next } });
                    }}
                  >
                    {d}
                  </button>
                ))}
              </div>
            </div>
          </section>

          <section class="card">
            <h2>Local archives</h2>
            <label class="inline">
              <input
                type="checkbox"
                checked={s.local.enabled}
                onChange={(e) => setLocal({ enabled: (e.target as HTMLInputElement).checked })}
              />
              Write archives to a directory
            </label>
            <label>
              Directory
              <input value={s.local.dir} onInput={(e) => setLocal({ dir: (e.target as HTMLInputElement).value })} />
            </label>
            <div class="row">
              <label>
                Keep the newest
                <input
                  type="number"
                  min={1}
                  value={s.local.keep_last}
                  onInput={(e) => setLocal({ keep_last: Number((e.target as HTMLInputElement).value) })}
                />
              </label>
              <label class="inline">
                <input
                  type="checkbox"
                  checked={s.local.include_thumbnails}
                  onChange={(e) => setLocal({ include_thumbnails: (e.target as HTMLInputElement).checked })}
                />
                Include thumbnails
              </label>
            </div>
            <label>
              Encryption passphrase {ov.secrets.local_passphrase_set && <span class="badge ok">set</span>}
              <span class="row">
                <input
                  type="password"
                  autocomplete="new-password"
                  placeholder={ov.secrets.local_passphrase_set ? "(unchanged)" : "leave empty for unencrypted archives"}
                  value={secrets.local_passphrase}
                  onInput={(e) => setSecrets({ ...secrets, local_passphrase: (e.target as HTMLInputElement).value })}
                />
                {secrets.local_passphrase && (
                  <input
                    type="password"
                    autocomplete="new-password"
                    aria-label="Passphrase again"
                    placeholder="once more"
                    value={again}
                    onInput={(e) => setAgain((e.target as HTMLInputElement).value)}
                  />
                )}
                {ov.secrets.local_passphrase_set && (
                  <button type="button" onClick={() => clearSecret("local_passphrase")}>
                    Remove
                  </button>
                )}
              </span>
            </label>
            <p class="muted">
              Archives are <code>tar.zst</code>; with a passphrase they are encrypted (age, scrypt) and named{" "}
              <code>.age</code>. Every archive is read back and verified after it is written.{" "}
              <b>Nobody can open them without the passphrase</b>: keep a copy of it outside this server.
            </p>
          </section>

          <section class="card">
            <h2>Proxmox Backup Server</h2>
            {!ov.pbs_client && (
              <p class="err">proxmox-backup-client is not installed in this container, so this target cannot run.</p>
            )}
            <label class="inline">
              <input
                type="checkbox"
                checked={s.pbs.enabled}
                onChange={(e) => setPbs({ enabled: (e.target as HTMLInputElement).checked })}
              />
              Back up to a Proxmox Backup Server
            </label>
            <label>
              Repository
              <input
                value={s.pbs.repository}
                placeholder="backup@pbs@pbs.example.org:8007:datastore"
                onInput={(e) => setPbs({ repository: (e.target as HTMLInputElement).value })}
              />
            </label>
            <label>
              Certificate fingerprint (SHA-256)
              <input
                value={s.pbs.fingerprint}
                placeholder="aa:bb:cc:… (32 bytes)"
                spellcheck={false}
                onInput={(e) => setPbs({ fingerprint: (e.target as HTMLInputElement).value.trim() })}
              />
            </label>
            <p class="muted">
              Copy the fingerprint from the Proxmox Backup Server dashboard (<i>Show Fingerprint</i>). It is pinned:
              whitepaper refuses to talk to a server presenting any other certificate and never trusts one
              automatically.
            </p>
            <label>
              Password or API-token secret {ov.secrets.pbs_password_set && <span class="badge ok">set</span>}
              <span class="row">
                <input
                  type="password"
                  autocomplete="new-password"
                  placeholder={
                    ov.secrets.pbs_password_set
                      ? "(unchanged)"
                      : "password of the user, or the secret of user@realm!token"
                  }
                  value={secrets.pbs_password}
                  onInput={(e) => setSecrets({ ...secrets, pbs_password: (e.target as HTMLInputElement).value })}
                />
                {ov.secrets.pbs_password_set && (
                  <button type="button" onClick={() => clearSecret("pbs_password")}>
                    Remove
                  </button>
                )}
              </span>
            </label>
            <div class="row">
              <label>
                Backup ID
                <input
                  value={s.pbs.backup_id}
                  onInput={(e) => setPbs({ backup_id: (e.target as HTMLInputElement).value })}
                />
              </label>
              <label>
                Namespace (optional)
                <input
                  value={s.pbs.namespace}
                  onInput={(e) => setPbs({ namespace: (e.target as HTMLInputElement).value })}
                />
              </label>
            </div>
            <label class="inline">
              <input
                type="checkbox"
                checked={s.pbs.change_detection}
                onChange={(e) => setPbs({ change_detection: (e.target as HTMLInputElement).checked })}
              />
              Fast incremental backups (skip unchanged files by metadata)
            </label>
            <div class="row">
              <button type="button" onClick={testPbs}>
                Test connection
              </button>
              <button type="button" onClick={listSnaps}>
                List snapshots
              </button>
            </div>
            {test && (
              <p class={test.ok ? "" : "err"}>
                {test.ok
                  ? `Connected (${test.details?.client}); ${test.details?.snapshots} snapshots under this backup ID.`
                  : test.error}
              </p>
            )}
            {snaps && (
              <div class="table">
                <table>
                  <thead>
                    <tr>
                      <th>Snapshot</th>
                      <th>Size</th>
                      <th>
                        <span class="sr">Encryption</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {snaps.map((x) => (
                      <tr key={x.snapshot}>
                        <td>{x.snapshot}</td>
                        <td>{fmtBytes(x.size)}</td>
                        <td>
                          {x.encrypted ? (
                            <span class="badge ok">encrypted</span>
                          ) : (
                            <span class="badge">not encrypted</span>
                          )}
                        </td>
                      </tr>
                    ))}
                    {!snaps.length && (
                      <tr>
                        <td colspan={3} class="muted">
                          No snapshots.
                        </td>
                      </tr>
                    )}
                  </tbody>
                </table>
              </div>
            )}
          </section>
          <section class="card">
            <h2>Client-side encryption</h2>
            <label class="inline">
              <input
                type="checkbox"
                checked={s.pbs.encrypt}
                onChange={(e) => setPbs({ encrypt: (e.target as HTMLInputElement).checked })}
              />
              Encrypt backups before they leave this server (Proxmox key)
            </label>
            {ov.pbs_key.exists ? (
              <div class="note-box">
                Key fingerprint <code>{ov.pbs_key.fingerprint?.slice(0, 23)}…</code> · created{" "}
                {fmtDate(ov.pbs_key.created)}
                <div class="row">
                  <button
                    onClick={() =>
                      attempt(() => download("/api/backup/pbs/key/download/", "whitepaper-pbs-encryption-key.json"))
                    }
                  >
                    Download key
                  </button>
                  <button
                    class="danger"
                    onClick={() =>
                      confirm(
                        "Delete the key from this server? Encrypted snapshots can only be restored if you saved the key elsewhere.",
                      ) && keyAction("delete")
                    }
                  >
                    Delete key
                  </button>
                </div>
              </div>
            ) : (
              <div class="row">
                <button onClick={() => keyAction("create")}>Create encryption key</button>
                <button onClick={() => setImporting(importing ? "" : " ")}>Import existing key…</button>
              </div>
            )}
            {importing !== "" && !ov.pbs_key.exists && (
              <div class="row">
                <textarea
                  rows={5}
                  aria-label="Encryption key"
                  placeholder='{"kdf": null, "data": "…", "fingerprint": "…"}'
                  value={importing.trim() === "" ? "" : importing}
                  onInput={(e) => setImporting((e.target as HTMLTextAreaElement).value || " ")}
                />
                <button onClick={() => keyAction("import", importing)}>Import</button>
              </div>
            )}
            <p class="muted">
              <b>Without this key, encrypted snapshots are unreadable — even for you.</b> Keep a copy outside this
              server (password manager, printed paper key).
            </p>
          </section>
          <section class="card">
            <h2>Retention on the server</h2>
            <label class="inline">
              <input
                type="checkbox"
                checked={s.pbs.prune.enabled}
                onChange={(e) => setPbs({ prune: { ...s.pbs.prune, enabled: (e.target as HTMLInputElement).checked } })}
              />
              Prune old snapshots after each backup
            </label>
            {s.pbs.prune.enabled && (
              <div class="row">
                {(["keep_last", "keep_daily", "keep_weekly", "keep_monthly", "keep_yearly"] as const).map((k) => (
                  <label key={k}>
                    {k.replace("keep_", "Keep ")}
                    <input
                      type="number"
                      min={0}
                      value={s.pbs.prune[k]}
                      onInput={(e) =>
                        setPbs({ prune: { ...s.pbs.prune, [k]: Number((e.target as HTMLInputElement).value) } })
                      }
                    />
                  </label>
                ))}
              </div>
            )}
            <p class="muted">
              Pruning needs the <i>Datastore.Prune</i> privilege (role DatastorePowerUser). With the plain
              DatastoreBackup role use a prune job on the server instead.
            </p>
          </section>

          {dirty.current && (
            <div class="savebar floating" role="status">
              <span>Not saved yet</span>
              <button
                onClick={() => {
                  setDraft(ov.settings);
                  setSecrets({ pbs_password: "", local_passphrase: "" });
                  setAgain("");
                }}
              >
                Discard
              </button>
              <button class="primary" onClick={save}>
                Save settings
              </button>
            </div>
          )}
        </>
      )}
      {tab === "restore" && (
        <section class="card">
          <h2>Restore</h2>
          <p>
            <b>Restoring is an offline step</b>, so a backup can never overwrite a running system.
          </p>
          <p>Stop whitepaper, restore into an empty directory, then start it pointing there:</p>
          <Verbatim label="Commands">{`# from a local archive
whitepaper restore --from whitepaper-backup-….tar.zst[.age] --to /restore   # passphrase: PAPERLESS_BACKUP_PASSPHRASE or --passphrase-file

# from Proxmox Backup Server (set PAPERLESS_BACKUP_PBS_PASSWORD)
whitepaper restore --pbs-snapshot host/${s.pbs.backup_id || "whitepaper"}/2026-01-01T02:30:00Z \\
  --repository ${s.pbs.repository || "user@pbs@host:datastore"} --fingerprint ${s.pbs.fingerprint ? `${s.pbs.fingerprint.slice(0, 11)}…` : "<fingerprint>"} \\
  [--keyfile whitepaper-pbs-encryption-key.json] --to /restore

PAPERLESS_DATA_DIR=/restore/data PAPERLESS_MEDIA_ROOT=/restore/media whitepaper serve`}</Verbatim>
        </section>
      )}

      {keyModal && (
        <Modal title="Save your encryption key now" onClose={() => setKeyModal(null)}>
          <p class="note-box">
            <b>This is the only time the key is shown in full.</b> Snapshots encrypted with it cannot be restored
            without it. Store a copy outside this server.
          </p>
          <textarea
            readOnly
            rows={7}
            aria-label="Encryption key"
            value={keyModal}
            onFocus={(e) => (e.target as HTMLTextAreaElement).select()}
          />
          <div class="row">
            <button onClick={() => copyText(keyModal)}>Copy</button>
            <button
              onClick={() =>
                saveBlob(new Blob([keyModal], { type: "application/json" }), "whitepaper-pbs-encryption-key.json")
              }
            >
              Download
            </button>
            <button class="primary" onClick={() => setKeyModal(null)}>
              I saved it
            </button>
          </div>
        </Modal>
      )}
    </>
  );
}
