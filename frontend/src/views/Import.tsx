// Moves a whole paperless-ngx archive here: send its export as a ZIP file, look at what is in it, import it.
import { signal } from "@preact/signals";
import type { ComponentChildren } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { ApiError, api, apiFetch, authed } from "../api";
import { nextPart, PART } from "../parts";
import { loadEntities } from "../session";
import { attempt, copyText, errMsg, Head, Link, toast, Verbatim } from "../ui";

interface Summary {
  documents: number;
  already_here: number;
  tags: number;
  correspondents: number;
  document_types: number;
  storage_paths: number;
  custom_fields: number;
  saved_views: number;
  new_users: string[];
  kept_users: string[];
  not_imported: Record<string, number>;
  problems: string[];
}
interface Report {
  imported: number;
  already_here: number;
  renumbered: number;
  new_users: string[];
  warnings: string[];
}
interface Job {
  state: "empty" | "uploading" | "checking" | "ready" | "importing" | "done" | "failed";
  name: string;
  size: number;
  received: number;
  step: string;
  done: number;
  total: number;
  summary: Summary | null;
  report: Report | null;
  error: string | null;
}

const EXPORT = "docker compose exec webserver document_exporter ../export --zip";
const STEPS: Record<string, string> = {
  unpack: "Unpacking the files",
  verify: "Checking the files",
  copy: "Copying the files",
  import: "Importing the documents",
  index: "Making the documents searchable",
};
const n = (count: number, one: string, many = `${one}s`) => `${count.toLocaleString("en")} ${count === 1 ? one : many}`;
const mb = (b: number) => (b > 1e9 ? `${(b / 1e9).toFixed(2)} GB` : `${(b / 1e6).toFixed(1)} MB`);

// Outside the page, so the file goes on being sent while the user looks at something else.
const job = signal<Job | null>(null);
const sending = signal<AbortController | null>(null);
const refresh = async () => {
  job.value = await api<Job>("/api/import/");
};
const warn = (e: BeforeUnloadEvent) => e.preventDefault();

async function send(file: File) {
  const stop = new AbortController();
  sending.value = stop;
  addEventListener("beforeunload", warn);
  let failures = 0;
  try {
    await refresh();
    for (;;) {
      const offset = nextPart(job.value, file, failures === 0 && job.value?.state !== "uploading");
      if (offset === null) return;
      try {
        const q = new URLSearchParams({ name: file.name, size: String(file.size), offset: String(offset) });
        const res = await apiFetch(`/api/import/upload/?${q}`, {
          method: "PUT",
          body: file.slice(offset, offset + PART),
          signal: stop.signal,
        });
        if (!res.ok) throw new ApiError(res.status, await res.json().catch(() => null));
        job.value = await res.json();
        failures = 0;
        if (job.value?.state !== "uploading") return;
      } catch (e) {
        const lost = !(e instanceof ApiError) || e.status >= 502;
        if (stop.signal.aborted || !lost || ++failures > 6) throw e;
        // a lost connection: wait, ask how much arrived, and go on from there
        await new Promise((r) => setTimeout(r, 1000 * 2 ** failures));
        await refresh().catch(() => {});
      }
    }
  } catch (e) {
    if (!stop.signal.aborted) toast(errMsg(e), true);
    if (e instanceof ApiError && e.status === 401) authed.value = false;
  } finally {
    removeEventListener("beforeunload", warn);
    sending.value = null;
  }
}

function Bar({ label, done, total }: { label: string; done: number; total: number }) {
  return (
    <label class="progress">
      {label}
      <progress max={total || 1} value={total ? done : undefined} />
    </label>
  );
}

function Names({ children, names }: { children: ComponentChildren; names: string[] }) {
  return names.length ? (
    <p>
      {children} <b>{names.join(", ")}</b>
    </p>
  ) : null;
}

export default function Import() {
  const [over, setOver] = useState(false);
  const [force, setForce] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const j = job.value;
  const busy = j?.state === "checking" || j?.state === "importing";
  useEffect(() => {
    refresh().catch((e) => toast(errMsg(e), true));
  }, []);
  useEffect(() => {
    if (!busy) return;
    const t = setInterval(() => refresh().catch(() => {}), 1000);
    return () => clearInterval(t);
  }, [busy]);
  // new labels and views show up without reloading the page
  const imported = j?.state === "done";
  useEffect(() => {
    if (imported) void loadEntities();
  }, [imported]);

  const pick = (list?: FileList | null) => {
    if (!list?.length || sending.value) return;
    if (list.length > 1 || !/\.zip$/i.test(list[0].name)) toast("Choose the one ZIP file of the export.", true);
    else {
      setForce(false);
      void send(list[0]);
    }
  };
  const discard = () =>
    attempt(async () => {
      await api("/api/import/", { method: "DELETE" });
      await refresh();
    });
  const cancel = () => {
    sending.value?.abort();
    void discard();
  };
  const start = () =>
    attempt(async () => {
      await api("/api/import/run/", { method: "POST", json: { force } });
      await refresh();
    });

  if (!j) return <p class="muted">Loading…</p>;
  const s = j.summary;
  const r = j.report;
  const fresh = s ? s.documents - s.already_here : 0;
  return (
    <>
      <Head title="Import from paperless-ngx" />
      {sending.value ? (
        <section>
          <Bar label={`Sending ${j.name}: ${mb(j.received)} of ${mb(j.size)}`} done={j.received} total={j.size} />
          <p class="muted">Keep this tab open until everything is sent. You can use the other pages meanwhile.</p>
          <button onClick={cancel}>Cancel</button>
        </section>
      ) : busy ? (
        <section>
          <Bar label={STEPS[j.step] ?? "Working"} done={j.done} total={j.total} />
          <p class="muted">This goes on when you close the page.</p>
        </section>
      ) : j.state === "ready" && s ? (
        <section>
          <h2>{j.name}</h2>
          {j.error && (
            <p class="err" role="alert">
              The import failed and nothing was changed: {j.error}
            </p>
          )}
          <p>
            <b>{n(fresh, "new document")}</b>
            {s.already_here > 0 && `, ${n(s.already_here, "document")} already here (left as they are)`}
          </p>
          <p>
            With{" "}
            {[
              n(s.tags, "tag"),
              n(s.correspondents, "correspondent"),
              n(s.document_types, "document type"),
              n(s.storage_paths, "storage path"),
              n(s.custom_fields, "custom field"),
              n(s.saved_views, "saved view"),
            ].join(", ")}
            . Those that exist here already are used, not doubled.
          </p>
          <Names names={s.new_users}>New accounts, which sign in with their paperless-ngx password:</Names>
          <Names names={s.kept_users}>Accounts that exist here and keep their password and permissions:</Names>
          <Names names={Object.entries(s.not_imported).map(([k, c]) => `${c} ${k}`)}>
            Not imported, because whitepaper has no such feature:
          </Names>
          {s.problems.length > 0 && (
            <div class="note-box">
              <b>{n(s.problems.length, "problem")} with the files.</b> Make a new export if you can.
              <ul>
                {s.problems.slice(0, 20).map((x) => (
                  <li key={x}>{x}</li>
                ))}
                {s.problems.length > 20 && <li>and {s.problems.length - 20} more</li>}
              </ul>
              <label class="inline">
                <input
                  type="checkbox"
                  checked={force}
                  onChange={(e) => setForce((e.target as HTMLInputElement).checked)}
                />
                Import anyway: damaged files as they are, documents with missing files not at all
              </label>
            </div>
          )}
          <div class="row">
            <button class="primary" disabled={s.problems.length > 0 && !force} onClick={start}>
              Import
            </button>
            <button onClick={discard}>Discard</button>
          </div>
        </section>
      ) : j.state === "done" && r ? (
        <section>
          <h2>Import finished</h2>
          <p>
            <b>{n(r.imported, "document")} imported</b>
            {r.already_here > 0 && `, ${r.already_here.toLocaleString("en")} already here`}
            {r.renumbered > 0 && `. ${n(r.renumbered, "document")} got a new number because theirs was taken`}.
          </p>
          <Names names={r.new_users}>New accounts:</Names>
          {r.warnings.length > 0 && (
            <ul>
              {r.warnings.slice(0, 100).map((w) => (
                <li key={w}>{w}</li>
              ))}
              {r.warnings.length > 100 && <li>and {r.warnings.length - 100} more</li>}
            </ul>
          )}
          <p>
            Apps connect to the address of this server and sign in again with the same username and password;
            paperless-ngx does not export their tokens.
          </p>
          <div class="row">
            <Link href="/documents">Show the documents</Link>
            <button onClick={discard}>Import another export</button>
          </div>
        </section>
      ) : (
        <>
          <p>
            Everything comes along: documents with their files and text, tags, correspondents, types, custom fields,
            notes, saved views, share links, accounts and permissions. Nothing that is here already is changed.
          </p>
          <section>
            <h2>1. Export</h2>
            <p>Run this where paperless-ngx runs. The ZIP file is then in its export folder.</p>
            <Verbatim label="Command">{EXPORT}</Verbatim>
            <button onClick={() => copyText(EXPORT)}>Copy</button>
          </section>
          <section>
            <h2>2. Choose the ZIP file</h2>
            {j.state === "failed" && (
              <p class="err" role="alert">
                {j.name} cannot be imported: {j.error}
              </p>
            )}
            {j.state === "uploading" && (
              <p class="note-box">
                {mb(j.received)} of {j.name} arrived before the connection was lost. Choose the same file to go on from
                there.
              </p>
            )}
            <div
              class={`drop${over ? " over" : ""}`}
              onDragOver={(e) => {
                e.preventDefault();
                setOver(true);
              }}
              onDragLeave={() => setOver(false)}
              onDrop={(e) => {
                e.preventDefault();
                setOver(false);
                pick(e.dataTransfer?.files);
              }}
            >
              <p>Drop the export here, or</p>
              <button class="primary" onClick={() => input.current?.click()}>
                Choose ZIP file
              </button>
              <input
                ref={input}
                type="file"
                accept=".zip,application/zip"
                hidden
                onChange={(e) => {
                  const el = e.target as HTMLInputElement;
                  pick(el.files);
                  el.value = "";
                }}
              />
            </div>
            <p class="muted">You see what is in it before anything is imported.</p>
          </section>
        </>
      )}
    </>
  );
}
