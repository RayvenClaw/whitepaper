import { useEffect, useRef, useState } from "preact/hooks";
import { TagChips, TagField } from "../about";
import { api, apiFetch, type Doc, download, type Entity, fileChanged, fileUrl, type Page } from "../api";
import { CfInput } from "../cf";
import { changes, rebase } from "../changes";
import { CleanTool } from "../clean";
import { CropProposals, CropTool, recutting } from "../crops";
import { useKeys } from "../keys";
import { recount } from "../menu";
import { parsePages } from "../pages";
import { type Panel, prefs, sorted } from "../prefs";
import { navigate, setGuard } from "../router";
import {
  appName,
  can,
  correspondents,
  customFields,
  docTypes,
  loadEntities,
  me,
  nameOf,
  queue,
  storagePaths,
  tags,
} from "../session";
import { Permissions, ShareLinks } from "../sharing";
import { trashed } from "../trash";
import { attempt, errMsg, fmtDate, Link, Modal, Seg, Thumb, toast, Verbatim } from "../ui";

const toForm = (d: Doc): Partial<Doc> => ({
  title: d.title,
  created: d.created_date,
  correspondent: d.correspondent,
  document_type: d.document_type,
  storage_path: d.storage_path,
  tags: d.tags,
  archive_serial_number: d.archive_serial_number,
  custom_fields: d.custom_fields,
});

/** Where this document stands in the list it was opened from. */
function QueueNav({ id }: { id: number }) {
  const q = queue.value;
  const at = q ? q.ids.indexOf(id) : -1;
  if (!q || at < 0) return null;
  const go = (n: number) => navigate(`/documents/${q.ids[n]}`);
  return (
    <nav class="queue" aria-label="Documents in this list">
      <Link href={q.href}>Back to list</Link>
      <span class="muted">
        {at + 1} of {q.ids.length}
      </span>
      <button disabled={at === 0} onClick={() => go(at - 1)}>
        ‹ Previous
      </button>
      <button disabled={at + 1 >= q.ids.length} onClick={() => go(at + 1)}>
        Next ›
      </button>
    </nav>
  );
}

/** Phones cannot show a PDF inside a page: Android has no reader for it, and an iPhone shows the first page only. */
const drawsPages = () =>
  navigator.pdfViewerEnabled === false || matchMedia("(pointer: coarse) and (max-width: 1000px)").matches;

function Reader({ doc, src }: { doc: Doc; src: string }) {
  const [drawn, setDrawn] = useState(drawsPages);
  if (!drawn || !doc.page_count) return <iframe src={src} title={doc.title} />;
  return (
    <div class="pages">
      {Array.from({ length: doc.page_count }, (_, i) => (
        <a key={i} href={src} target="_blank" rel="noopener" title="Open the PDF">
          <img
            src={fileUrl(doc, `page/${i + 1}`)}
            alt={`Page ${i + 1} of ${doc.page_count}`}
            loading="lazy"
            // the server cannot draw it: whatever the browser makes of the file
            onError={() => i === 0 && setDrawn(false)}
          />
        </a>
      ))}
    </div>
  );
}

/** Drawn anew for every document (see `show` in main.tsx), so `id` never changes here. */
export default function DocDetail({ id }: { id: number }) {
  const [doc, setDoc] = useState<Doc>();
  const [form, setForm] = useState<Partial<Doc>>({});
  const [src, setSrc] = useState<string>();
  const [rev, setRev] = useState(0);
  const [note, setNote] = useState("");
  const [failed, setFailed] = useState("");
  const [noPreview, setNoPreview] = useState(false);
  const [busy, setBusy] = useState(false);
  const [processing, setProcessing] = useState(false);
  const [dialog, setDialog] = useState<"share" | "permissions" | null>(null);
  const [phoneTab, setPhoneTab] = useState<"details" | "preview">("details");
  const alive = useRef(true);
  /** What the form was filled with. */
  const base = useRef<Partial<Doc>>({});
  const modified = useRef("");
  const dirty = useRef(false);
  dirty.current = !!doc && (Object.keys(changes(base.current, form)).length > 0 || !!note.trim());

  /** Take over what the server has. What was entered since the form was like `since` stays. */
  const adopt = (d: Doc, since = base.current) => {
    setDoc(d);
    modified.current = d.modified;
    document.title = `${d.title} · ${appName()}`;
    const there = toForm(d);
    base.current = there;
    setForm((cur) => ({ ...there, ...rebase(since, cur, there) }));
  };
  useEffect(() => {
    api<Doc>(`/api/documents/${id}/`)
      .then((d) => alive.current && adopt(d))
      .catch((e) => setFailed(errMsg(e)));
    setGuard(() => !dirty.current || confirm("Leave without saving your changes?"));
    const unload = (e: BeforeUnloadEvent) => {
      if (dirty.current) e.preventDefault();
    };
    addEventListener("beforeunload", unload);
    return () => {
      alive.current = false;
      setGuard(null);
      removeEventListener("beforeunload", unload);
    };
  }, []);
  const wantsPreview = prefs().previewSide !== "off";
  useEffect(() => {
    if (!doc || !wantsPreview) return;
    let on = true;
    setNoPreview(false);
    // the address stays the same when only the title and the like are saved: the reader keeps its place in the file
    const url = fileUrl(doc, "preview");
    // a frame cannot tell that there is no file
    apiFetch(url, { method: "HEAD" })
      .then((r) => on && (r.ok ? setSrc(url) : setNoPreview(true)))
      .catch(() => on && setNoPreview(true));
    return () => {
      on = false;
    };
  }, [doc?.id, rev, wantsPreview]);
  // cut on the upload page a moment ago: the file shown now is replaced when that is done
  const cutting = !!recutting.value[id];
  const wasCutting = useRef(false);
  useEffect(() => {
    if (cutting) setProcessing(true);
    else if (wasCutting.current) {
      api<Doc>(`/api/documents/${id}/`)
        .then((d) => alive.current && adopt(d))
        .catch(() => {})
        .finally(() => {
          if (!alive.current) return;
          setRev((r) => r + 1);
          setProcessing(false);
        });
    }
    wasCutting.current = cutting;
  }, [cutting]);

  const formBox = useRef<HTMLFormElement>(null);
  const titleField = useRef<HTMLInputElement>(null);
  const step = (n: number) => {
    const ids = queue.value?.ids ?? [];
    const to = ids.includes(id) ? ids[ids.indexOf(id) + n] : undefined;
    if (to !== undefined) navigate(`/documents/${to}`);
  };
  useKeys({
    j: () => step(1),
    k: () => step(-1),
    e: () => titleField.current?.focus(),
    "mod+s": () => !busy && formBox.current?.requestSubmit(),
  });

  if (failed)
    return (
      <>
        <QueueNav id={id} />
        <h1>Document #{id}</h1>
        <p class="err">{failed}</p>
      </>
    );
  if (!doc) return <p class="muted">Loading…</p>;
  const isImage = !doc.archived_file_name && doc.mime_type.startsWith("image/");
  const edit = doc.user_can_change && can("change_document");
  const mine = !!me.value?.user.is_superuser || doc.owner === null || doc.owner === me.value?.user.id;
  const set = <K extends keyof Doc>(k: K, v: Doc[K] | null) => setForm((cur) => ({ ...cur, [k]: v }));
  const num = (v: string) => (v === "" ? null : Number(v));
  const at = queue.value ? queue.value.ids.indexOf(id) : -1;
  const following = at >= 0 ? queue.value?.ids[at + 1] : undefined;

  const inboxTags = tags.value.filter((t) => t.is_inbox_tag).map((t) => t.id);
  const save = async (patch: Partial<Doc> = {}) => {
    setBusy(true);
    // a document the user went through and saved counts as checked, if that is wanted
    // (an inbox tag that was only just added is meant to stay)
    const old = inboxTags.filter((t) => doc.tags.includes(t));
    const checked = prefs().saveReviews ? { tags: form.tags?.filter((t) => !old.includes(t)) } : {};
    try {
      // only what was changed here: the rest may have been changed elsewhere since this page was opened
      const want = { ...form, ...checked, ...patch };
      let json = changes(base.current, want);
      if (json.tags || json.custom_fields)
        json = rebase(base.current, want, toForm(await api<Doc>(`/api/documents/${id}/`)));
      adopt(await api<Doc>(`/api/documents/${id}/`, { method: "PATCH", json }), form);
      toast("Saved");
      recount();
      return true;
    } catch (e) {
      toast(errMsg(e), true);
      return false;
    } finally {
      setBusy(false);
    }
  };
  /** On to the next document of the list, or back to the list after the last one. */
  const onward = () => {
    // the form is saved; an unfinished note still asks
    dirty.current = !!note.trim();
    if (following) navigate(`/documents/${following}`);
    else navigate(queue.value && at >= 0 ? queue.value.href : "/documents");
  };
  const { previewSide, tagPicker, afterSave, openPanels, askTrash } = prefs();
  const open = (panel: Panel) => openPanels.includes(panel);
  const inInbox = !!form.tags?.some((t) => inboxTags.includes(t));
  const done = async () => {
    const ok = await save({ tags: form.tags?.filter((t) => !inboxTags.includes(t)) });
    if (ok && at >= 0) onward();
  };
  const del = async () => {
    if (askTrash && !confirm("Move this document to the trash?")) return;
    try {
      await api(`/api/documents/${id}/`, { method: "DELETE" });
      dirty.current = false;
      setNote("");
      setGuard(null);
      const before = queue.value;
      onward();
      if (before) queue.value = { ...before, ids: before.ids.filter((x) => x !== id) };
      recount();
      const back = () => {
        queue.value = before;
        navigate(`/documents/${id}`);
      };
      trashed(`“${doc.title}”`, [id], back);
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const addNote = async () => {
    if (!note.trim() || busy) return;
    setBusy(true);
    try {
      const notes = await api<Doc["notes"]>(`/api/documents/${id}/notes/`, { method: "POST", json: { note } });
      setDoc((d) => d && { ...d, notes });
      setNote("");
    } catch (e) {
      toast(errMsg(e), true);
    } finally {
      setBusy(false);
    }
  };
  const delNote = (nid: number) =>
    confirm("Delete this note?") &&
    attempt(async () => {
      const notes = await api<Doc["notes"]>(`/api/documents/${id}/notes/?id=${nid}`, { method: "DELETE" });
      setDoc((d) => d && { ...d, notes });
    });
  const newEntity = async (kind: "tags" | "correspondents" | "document_types") => {
    const name = prompt("Name");
    if (name) await createEntity(kind, name);
  };
  const createEntity = async (kind: "tags" | "correspondents" | "document_types", name: string) => {
    try {
      const e = await api<{ id: number }>(`/api/${kind}/`, { method: "POST", json: { name } });
      await loadEntities();
      if (kind === "tags") setForm((cur) => ({ ...cur, tags: [...(cur.tags ?? []), e.id] }));
      else if (kind === "correspondents") set("correspondent", e.id);
      else set("document_type", e.id);
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  /** The server changed the file and reads its text again in the background: follow until that is done. */
  const follow = async () => {
    const refresh = () => {
      fileChanged(id);
      setRev((r) => r + 1);
    };
    refresh();
    setProcessing(true);
    for (let i = 0; i < 90 && alive.current; i++) {
      await new Promise((r) => setTimeout(r, 2000));
      const d = await api<Doc>(`/api/documents/${id}/`).catch(() => null);
      if (!alive.current || !d || d.modified === modified.current) continue;
      adopt(d);
      refresh();
      break;
    }
    // also when the user has left: the list's thumbnail is another one now
    fileChanged(id);
    if (alive.current) setProcessing(false);
  };
  const cfs = form.custom_fields ?? [];
  const sel = (
    label: string,
    value: number | null | undefined,
    list: Entity[],
    on: (v: number | null) => void,
    add?: () => void,
  ) => (
    <label>
      {label}
      <span class="row">
        <select value={value ?? ""} disabled={!edit} onChange={(e) => on(num((e.target as HTMLSelectElement).value))}>
          <option value="">—</option>
          {sorted(list).map((l) => (
            <option key={l.id} value={l.id}>
              {l.name}
            </option>
          ))}
        </select>
        {add && edit && (
          <button
            type="button"
            title={`New ${label.toLowerCase()}`}
            aria-label={`New ${label.toLowerCase()}`}
            onClick={add}
          >
            +
          </button>
        )}
      </span>
    </label>
  );

  return (
    <>
      <QueueNav id={id} />
      {wantsPreview && (
        <div class="phone-only">
          <Seg
            label="Show"
            value={phoneTab}
            options={[
              ["details", "Details"],
              ["preview", "Preview"],
            ]}
            onChange={setPhoneTab}
          />
        </div>
      )}
      <div class={`detail preview-${previewSide} show-${wantsPreview ? phoneTab : "details"}`}>
        {wantsPreview && (
          <section class="preview">
            {src && !noPreview ? (
              isImage ? (
                <img src={src} alt={doc.title} />
              ) : (
                <Reader doc={doc} src={src} />
              )
            ) : (
              <p class="muted">{noPreview ? "No preview available." : "Loading preview…"}</p>
            )}
          </section>
        )}
        <section class="meta">
          <h1>{doc.title}</h1>
          <div class="actions">
            <a class="button" href={fileUrl(doc, "preview")} target="_blank" rel="noopener">
              Open
            </a>
            <button onClick={() => attempt(() => download(`/api/documents/${id}/download/`))}>Download</button>
            <button onClick={() => attempt(() => download(`/api/documents/${id}/download/?original=true`))}>
              Download original
            </button>
            {(can("add_sharelink") || can("view_sharelink")) && (
              <button onClick={() => setDialog("share")}>Share link</button>
            )}
            {edit && mine && <button onClick={() => setDialog("permissions")}>Permissions</button>}
          </div>
          {edit && !processing && <CropProposals id={id} onChanged={follow} />}
          {edit && (
            <Suggestions
              id={id}
              form={form}
              onTag={(t) => setForm((cur) => ({ ...cur, tags: [...(cur.tags ?? []), t] }))}
              onSet={set}
              onNew={(name) => createEntity("correspondents", name)}
            />
          )}
          <form
            ref={formBox}
            onSubmit={(e) => {
              e.preventDefault();
              if (edit) void save().then((ok) => ok && afterSave === "next" && at >= 0 && onward());
            }}
          >
            <label>
              Title
              <input
                ref={titleField}
                value={form.title ?? ""}
                disabled={!edit}
                maxLength={128}
                onInput={(e) => set("title", (e.target as HTMLInputElement).value)}
              />
            </label>
            <div class="two">
              <label>
                Created
                <input
                  type="date"
                  value={form.created ?? ""}
                  disabled={!edit}
                  onInput={(e) => set("created", (e.target as HTMLInputElement).value)}
                />
              </label>
              <label>
                Archive serial number
                <span class="row">
                  <input
                    type="number"
                    value={form.archive_serial_number ?? ""}
                    disabled={!edit}
                    onInput={(e) => set("archive_serial_number", num((e.target as HTMLInputElement).value))}
                  />
                  {edit && form.archive_serial_number == null && (
                    <button
                      type="button"
                      onClick={() =>
                        attempt(async () => set("archive_serial_number", await api<number>("/api/documents/next_asn/")))
                      }
                    >
                      Next free
                    </button>
                  )}
                </span>
              </label>
            </div>
            {sel(
              "Correspondent",
              form.correspondent,
              correspondents.value,
              (v) => set("correspondent", v),
              () => newEntity("correspondents"),
            )}
            {sel(
              "Document type",
              form.document_type,
              docTypes.value,
              (v) => set("document_type", v),
              () => newEntity("document_types"),
            )}
            {sel("Storage path", form.storage_path, storagePaths.value, (v) => set("storage_path", v))}
            <fieldset>
              <legend>
                Tags{" "}
                {edit && (
                  <button type="button" title="New tag" aria-label="New tag" onClick={() => newEntity("tags")}>
                    +
                  </button>
                )}
              </legend>
              {tagPicker === "list" ? (
                <TagField
                  label="Tags of this document"
                  value={form.tags ?? []}
                  disabled={!edit}
                  onChange={(t) => set("tags", t)}
                />
              ) : (
                <TagChips value={form.tags ?? []} disabled={!edit} onChange={(t) => set("tags", t)} />
              )}
            </fieldset>
            {(cfs.length > 0 || (edit && customFields.value.length > 0)) && (
              <fieldset>
                <legend>Custom fields</legend>
                {cfs.map((c) => {
                  const def = customFields.value.find((f) => f.id === c.field);
                  return (
                    <div class="cf" key={c.field}>
                      <label>
                        {def?.name ?? `#${c.field}`}
                        <CfInput
                          def={def}
                          value={c.value}
                          disabled={!edit}
                          onChange={(value) =>
                            setForm((cur) => ({
                              ...cur,
                              custom_fields: cur.custom_fields?.map((x) => (x.field === c.field ? { ...x, value } : x)),
                            }))
                          }
                        />
                      </label>
                      {edit && (
                        <button
                          type="button"
                          aria-label="Remove field"
                          onClick={() =>
                            set(
                              "custom_fields",
                              cfs.filter((x) => x.field !== c.field),
                            )
                          }
                        >
                          ×
                        </button>
                      )}
                    </div>
                  );
                })}
                {edit && customFields.value.some((f) => !cfs.some((c) => c.field === f.id)) && (
                  <select
                    aria-label="Add custom field"
                    onChange={(e) => {
                      const v = Number((e.target as HTMLSelectElement).value);
                      if (v) set("custom_fields", [...cfs, { field: v, value: null }]);
                      (e.target as HTMLSelectElement).value = "";
                    }}
                  >
                    <option value="">Add field…</option>
                    {customFields.value
                      .filter((f) => !cfs.some((c) => c.field === f.id))
                      .map((f) => (
                        <option key={f.id} value={f.id}>
                          {f.name}
                        </option>
                      ))}
                  </select>
                )}
              </fieldset>
            )}
            {edit && (
              <div class="row savebar">
                <button class="primary" disabled={busy}>
                  Save
                </button>
                {following && (
                  <button type="button" disabled={busy} onClick={async () => (await save()) && onward()}>
                    Save &amp; next
                  </button>
                )}
                {inInbox && (
                  <button type="button" disabled={busy} onClick={done} title="Saves and takes the inbox tag off">
                    {following ? "Done, next" : "Remove from inbox"}
                  </button>
                )}
                {can("delete_document") && (
                  <button type="button" class="danger end" disabled={busy} onClick={del}>
                    Delete
                  </button>
                )}
              </div>
            )}
          </form>
          <dl>
            <dt>Added</dt>
            <dd>{fmtDate(doc.added)}</dd>
            <dt>Pages</dt>
            <dd>{doc.page_count ?? "?"}</dd>
            <dt>File</dt>
            <dd>
              {doc.original_file_name} ({doc.mime_type})
            </dd>
          </dl>
          <details open={open("notes")}>
            <summary>Notes ({doc.notes.length})</summary>
            {doc.notes.map((n) => (
              <div class="note" key={n.id}>
                <p>{n.note}</p>
                <small>
                  {n.user && `${n.user.username} · `}
                  {fmtDate(n.created)}
                </small>
                {edit && (
                  <button onClick={() => delNote(n.id)} aria-label="Delete note">
                    ×
                  </button>
                )}
              </div>
            ))}
            {edit && (
              <div class="row">
                <textarea
                  value={note}
                  onInput={(e) => setNote((e.target as HTMLTextAreaElement).value)}
                  placeholder="Add a note"
                  aria-label="New note"
                />
                <button disabled={busy} onClick={addNote}>
                  Add
                </button>
              </div>
            )}
          </details>
          {edit && <FileTools doc={doc} open={open("tools")} processing={processing} onChanged={follow} />}
          <Similar id={id} open={open("similar")} />
          <details open={open("content")}>
            <summary>Content</summary>
            <Verbatim label="Content">{doc.content || "(no text extracted)"}</Verbatim>
          </details>
        </section>
      </div>
      {dialog === "share" && (
        <Modal title="Share links" onClose={() => setDialog(null)}>
          <ShareLinks document={id} />
          <div class="row">
            <button onClick={() => setDialog(null)}>Close</button>
          </div>
        </Modal>
      )}
      {dialog === "permissions" && (
        <Permissions
          ids={[id]}
          onClose={() => setDialog(null)}
          onSaved={() => {
            api<Doc>(`/api/documents/${id}/`)
              .then((d) => adopt(d))
              // the owner may have given the document away
              .catch(() => {
                dirty.current = false;
                navigate("/documents");
              });
          }}
        />
      )}
    </>
  );
}

interface Suggested {
  tags: number[];
  correspondents: number[];
  document_types: number[];
  storage_paths: number[];
  dates: string[];
  /** A company in the text that is no correspondent yet. */
  new_correspondent?: string | null;
}
/** What the matching rules and the classifier read from the text, as far as the form does not say it already. */
function Suggestions({
  id,
  form,
  onTag,
  onSet,
  onNew,
}: {
  id: number;
  form: Partial<Doc>;
  onTag: (id: number) => void;
  onSet: <K extends keyof Doc>(k: K, v: Doc[K]) => void;
  onNew: (correspondent: string) => void;
}) {
  const [s, setS] = useState<Suggested>();
  useEffect(() => {
    api<Suggested>(`/api/documents/${id}/suggestions/`)
      .then(setS)
      .catch(() => {});
  }, []);
  if (!s) return null;
  const known = (list: { id: number }[], x: number) => list.some((e) => e.id === x);
  const named = (n: string) => correspondents.value.some((e) => e.name.toLowerCase() === n.toLowerCase());
  const chips: [string, () => void][] = [
    ...s.tags
      .filter((t) => !form.tags?.includes(t) && known(tags.value, t))
      .map((t): [string, () => void] => [`Tag: ${nameOf(tags.value, t)}`, () => onTag(t)]),
    ...s.correspondents
      .filter((x) => x !== form.correspondent && known(correspondents.value, x))
      .map((x): [string, () => void] => [
        `Correspondent: ${nameOf(correspondents.value, x)}`,
        () => onSet("correspondent", x),
      ]),
    ...(s.new_correspondent && !form.correspondent && !named(s.new_correspondent)
      ? [s.new_correspondent].map((n): [string, () => void] => [`New correspondent: ${n}`, () => onNew(n)])
      : []),
    ...s.document_types
      .filter((x) => x !== form.document_type && known(docTypes.value, x))
      .map((x): [string, () => void] => [`Type: ${nameOf(docTypes.value, x)}`, () => onSet("document_type", x)]),
    ...s.storage_paths
      .filter((x) => x !== form.storage_path && known(storagePaths.value, x))
      .map((x): [string, () => void] => [
        `Storage path: ${nameOf(storagePaths.value, x)}`,
        () => onSet("storage_path", x),
      ]),
    ...s.dates
      .filter((d) => d !== form.created)
      .map((d): [string, () => void] => [`Date: ${fmtDate(d)}`, () => onSet("created", d)]),
  ];
  if (!chips.length) return null;
  return (
    <div class="chips" role="group" aria-label="Suggestions">
      <span class="muted">Suggestions</span>
      {chips.map(([label, apply]) => (
        <button key={label} class="chip" onClick={apply}>
          + {label}
        </button>
      ))}
    </div>
  );
}

function Similar({ id, open }: { id: number; open: boolean }) {
  const [docs, setDocs] = useState<Doc[]>();
  const load = () =>
    attempt(async () =>
      setDocs(
        (await api<Page<Doc>>(`/api/documents/?more_like_id=${id}&page_size=6&fields=id,title,created,added,modified`))
          .results,
      ),
    );
  return (
    <details open={open} onToggle={(e) => (e.currentTarget as HTMLDetailsElement).open && !docs && load()}>
      <summary>Similar documents</summary>
      {docs ? (
        <ul class="cards">
          {docs.map((d) => (
            <li key={d.id}>
              <Link href={`/documents/${d.id}`}>
                <Thumb d={d} />
                <span>
                  {d.title}
                  <small>{fmtDate(d.created)}</small>
                </span>
              </Link>
            </li>
          ))}
          {!docs.length && <li class="muted">Nothing similar found.</li>}
        </ul>
      ) : (
        <p class="muted">Loading…</p>
      )}
    </details>
  );
}

/** Operations on the file itself. Turning and removing pages change the stored file, so each asks first. */
function FileTools({
  doc,
  open,
  processing,
  onChanged,
}: {
  doc: Doc;
  open: boolean;
  processing: boolean;
  onChanged: () => void;
}) {
  const [remove, setRemove] = useState("");
  const [parts, setParts] = useState("");
  const [trash, setTrash] = useState(false);
  const [busy, setBusy] = useState(false);
  const pdf = doc.mime_type === "application/pdf";
  const pages = doc.page_count ?? undefined;
  const off = busy || processing;
  const run = async (question: string, path: string, json: object, message: string) => {
    if (!confirm(question)) return false;
    setBusy(true);
    try {
      await api(path, { method: "POST", json });
      toast(message);
      return true;
    } catch (e) {
      toast(errMsg(e), true);
      return false;
    } finally {
      setBusy(false);
    }
  };
  const bulk = "/api/documents/bulk_edit/";
  const documents = [doc.id];
  const rotate = async (degrees: number) => {
    const q = "Turn all pages? This changes the stored file, the original included.";
    if (await run(q, "/api/documents/rotate/", { documents, degrees }, "Pages turned")) onChanged();
  };
  const removePages = async () => {
    const list = [...new Set(parsePages(remove, pages)?.flat())];
    if (!list.length) return toast(`Enter pages like 2, 5-7${pages ? ` (1 to ${pages})` : ""}`, true);
    if (list.length === pages) return toast("At least one page has to stay", true);
    const q = `Delete ${list.length === 1 ? `page ${list[0]}` : `${list.length} pages (${remove})`} for good? This changes the stored file, the original included, and cannot be undone.`;
    if (await run(q, bulk, { documents, method: "delete_pages", parameters: { pages: list } }, "Pages deleted")) {
      setRemove("");
      onChanged();
    }
  };
  const split = async () => {
    const groups = parsePages(parts, pages);
    if (!groups) return toast(`Enter parts like 1-2, 3${pages ? ` (pages 1 to ${pages})` : ""}`, true);
    const q = `Create ${groups.length} new document${groups.length === 1 ? "" : "s"} from this one${trash ? " and move this one to the trash" : ""}?`;
    const parameters = { pages: groups, delete_originals: trash };
    if (await run(q, bulk, { documents, method: "split", parameters }, "The parts appear once they are processed")) {
      setParts("");
      if (trash) navigate("/tasks");
    }
  };
  const again = async () => {
    const q = "Read the text of this document again? The text stored now is replaced.";
    if (await run(q, "/api/documents/reprocess/", { documents }, "Reading the text again")) onChanged();
  };
  return (
    <details open={open}>
      <summary>File tools {processing && <span class="badge">processing</span>}</summary>
      <div class="row">
        {pdf && (
          <>
            <button disabled={off} onClick={() => rotate(270)}>
              Turn left
            </button>
            <button disabled={off} onClick={() => rotate(90)}>
              Turn right
            </button>
            <button disabled={off} onClick={() => rotate(180)}>
              Turn 180°
            </button>
          </>
        )}
        <button disabled={off} onClick={again}>
          Read text again
        </button>
      </div>
      {pdf && pages !== 1 && (
        <>
          <div class="row">
            <label>
              Delete pages
              <input
                value={remove}
                placeholder="2, 5-7"
                onInput={(e) => setRemove((e.target as HTMLInputElement).value)}
              />
            </label>
            <button class="danger" disabled={off || !remove.trim()} onClick={removePages}>
              Delete pages
            </button>
          </div>
          <div class="row">
            <label>
              Split into documents
              <input
                value={parts}
                placeholder="1-2, 3"
                onInput={(e) => setParts((e.target as HTMLInputElement).value)}
              />
            </label>
            <button disabled={off || !parts.trim()} onClick={split}>
              Split
            </button>
          </div>
          {can("delete_document") && (
            <label class="inline">
              <input
                type="checkbox"
                checked={trash}
                onChange={(e) => setTrash((e.target as HTMLInputElement).checked)}
              />
              Move this document to the trash after splitting
            </label>
          )}
        </>
      )}
      {(pdf || doc.mime_type.startsWith("image/")) && (
        <>
          <CleanTool id={doc.id} off={off} onChanged={onChanged} />
          <CropTool id={doc.id} pages={pages ?? 1} off={off} onChanged={onChanged} />
        </>
      )}
    </details>
  );
}
