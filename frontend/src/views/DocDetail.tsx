import { useEffect, useState } from "preact/hooks";
import { api, blobUrl, type Doc, download } from "../api";
import { navigate } from "../router";
import { can, correspondents, customFields, docTypes, loadEntities, storagePaths, tags } from "../session";
import { attempt, errMsg, fmtDate, toast } from "../ui";

export default function DocDetail({ id }: { id: number }) {
  const [doc, setDoc] = useState<Doc>();
  const [form, setForm] = useState<Partial<Doc>>({});
  const [src, setSrc] = useState<string>();
  const [mime, setMime] = useState("application/pdf");
  const [note, setNote] = useState("");
  const [shareUrl, setShareUrl] = useState("");
  const [failed, setFailed] = useState("");
  const [noPreview, setNoPreview] = useState(false);

  const load = () =>
    api<Doc>(`/api/documents/${id}/`)
      .then((d) => {
        setDoc(d);
        document.title = `${d.title} · whitepaper`;
        setForm({
          title: d.title,
          created: d.created_date,
          correspondent: d.correspondent,
          document_type: d.document_type,
          storage_path: d.storage_path,
          tags: d.tags,
          archive_serial_number: d.archive_serial_number,
          custom_fields: d.custom_fields,
        });
      })
      .catch((e) => setFailed(errMsg(e)));
  useEffect(() => {
    setDoc(undefined);
    setSrc(undefined);
    setShareUrl("");
    setNote("");
    setFailed("");
    setNoPreview(false);
    void load();
  }, [id]);
  useEffect(() => {
    if (!doc) return;
    blobUrl(`/api/documents/${id}/preview/`)
      .then(setSrc)
      .catch(() => setNoPreview(true));
    setMime(doc.archived_file_name || !doc.mime_type.startsWith("image/") ? "application/pdf" : doc.mime_type);
  }, [doc?.id]);

  if (failed)
    return (
      <>
        <h1>Document #{id}</h1>
        <p class="err">{failed}</p>
      </>
    );
  if (!doc) return <p class="muted">Loading…</p>;
  const edit = doc.user_can_change && can("change_document");
  const set = <K extends keyof Doc>(k: K, v: Doc[K] | null) => setForm((cur) => ({ ...cur, [k]: v }));
  const num = (v: string) => (v === "" ? null : Number(v));
  const save = async () => {
    try {
      setDoc(await api<Doc>(`/api/documents/${id}/`, { method: "PATCH", json: form }));
      toast("Saved");
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const del = async () => {
    if (!confirm("Move this document to the trash?")) return;
    try {
      await api(`/api/documents/${id}/`, { method: "DELETE" });
      navigate("/documents");
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const addNote = async () => {
    if (!note.trim()) return;
    try {
      const notes = await api<Doc["notes"]>(`/api/documents/${id}/notes/`, { method: "POST", json: { note } });
      setDoc({ ...doc, notes });
      setNote("");
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const delNote = (nid: number) =>
    confirm("Delete this note?") &&
    attempt(async () => {
      const notes = await api<Doc["notes"]>(`/api/documents/${id}/notes/?id=${nid}`, { method: "DELETE" });
      setDoc({ ...doc, notes });
    });
  const original = doc.original_file_name ?? doc.title;
  const share = async () => {
    try {
      const s = await api<{ slug: string }>("/api/share_links/", {
        method: "POST",
        json: { document: id, file_version: "archive" },
      });
      setShareUrl(`${location.origin}/share/${s.slug}`);
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const newEntity = async (kind: "tags" | "correspondents" | "document_types") => {
    const name = prompt("Name");
    if (!name) return;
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
  const cfs = form.custom_fields ?? [];
  const setCf = (field: number, value: unknown) =>
    set(
      "custom_fields",
      cfs.map((c) => (c.field === field ? { ...c, value } : c)),
    );
  const cfInput = (field: number, value: unknown) => {
    const def = customFields.value.find((f) => f.id === field);
    const on = (v: unknown) => setCf(field, v);
    const str = value == null ? "" : String(value);
    switch (def?.data_type) {
      case "boolean":
        return (
          <input
            type="checkbox"
            checked={!!value}
            disabled={!edit}
            onChange={(e) => on((e.target as HTMLInputElement).checked)}
          />
        );
      case "integer":
      case "float":
        return (
          <input
            type="number"
            step={def.data_type === "float" ? "any" : "1"}
            value={str}
            disabled={!edit}
            onInput={(e) => {
              const v = (e.target as HTMLInputElement).value;
              on(v === "" ? null : Number(v));
            }}
          />
        );
      case "date":
        return (
          <input
            type="date"
            value={str}
            disabled={!edit}
            onInput={(e) => on((e.target as HTMLInputElement).value || null)}
          />
        );
      case "select":
        return (
          <select value={str} disabled={!edit} onChange={(e) => on((e.target as HTMLSelectElement).value || null)}>
            <option value="">—</option>
            {(def.extra_data?.select_options ?? []).map((o) => (
              <option value={o.id}>{o.label}</option>
            ))}
          </select>
        );
      case "documentlink":
        return (
          <input
            value={Array.isArray(value) ? value.join(", ") : ""}
            disabled={!edit}
            placeholder="document ids, comma separated"
            onInput={(e) =>
              on(
                (e.target as HTMLInputElement).value
                  .split(",")
                  .map((x) => Number(x.trim()))
                  .filter((x) => x > 0),
              )
            }
          />
        );
      default:
        return def?.data_type === "url" ? (
          <input type="url" value={str} disabled={!edit} onInput={(e) => on((e.target as HTMLInputElement).value)} />
        ) : (
          <input
            type="text"
            value={str}
            disabled={!edit}
            onInput={(e) => on((e.target as HTMLInputElement).value)}
            placeholder={def?.data_type === "monetary" ? "EUR12.50" : ""}
          />
        );
    }
  };
  const sel = (
    label: string,
    value: number | null | undefined,
    list: { id: number; name: string }[],
    on: (v: number | null) => void,
    add?: () => void,
  ) => (
    <label>
      {label}
      <span class="row">
        <select value={value ?? ""} disabled={!edit} onChange={(e) => on(num((e.target as HTMLSelectElement).value))}>
          <option value="">—</option>
          {list.map((l) => (
            <option value={l.id}>{l.name}</option>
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
    <div class="detail">
      <section class="preview">
        {src ? (
          mime.startsWith("image/") ? (
            <img src={src} alt={doc.title} />
          ) : (
            <iframe src={src} title={doc.title} />
          )
        ) : (
          <p class="muted">{noPreview ? "No preview available." : "Loading preview…"}</p>
        )}
      </section>
      <section class="meta">
        <h1>{doc.title}</h1>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <label>
            Title
            <input
              value={form.title ?? ""}
              disabled={!edit}
              maxLength={128}
              onInput={(e) => set("title", (e.target as HTMLInputElement).value)}
            />
          </label>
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
            <input
              type="number"
              value={form.archive_serial_number ?? ""}
              disabled={!edit}
              onInput={(e) => set("archive_serial_number", num((e.target as HTMLInputElement).value))}
            />
          </label>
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
            <div class="chips">
              {tags.value.map((t) => {
                const on = form.tags?.includes(t.id);
                return (
                  <button
                    type="button"
                    key={t.id}
                    class={`chip${on ? " on" : ""}`}
                    aria-pressed={!!on}
                    disabled={!edit}
                    style={{ "--chip-bg": t.color, "--chip-fg": t.text_color }}
                    onClick={() =>
                      set("tags", on ? form.tags!.filter((x) => x !== t.id) : [...(form.tags ?? []), t.id])
                    }
                  >
                    {t.name}
                  </button>
                );
              })}
            </div>
          </fieldset>
          {(cfs.length > 0 || (edit && customFields.value.length > 0)) && (
            <fieldset>
              <legend>Custom fields</legend>
              {cfs.map((c) => (
                <div class="cf" key={c.field}>
                  <label>
                    {customFields.value.find((f) => f.id === c.field)?.name ?? `#${c.field}`}
                    {cfInput(c.field, c.value)}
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
              ))}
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
                      <option value={f.id}>{f.name}</option>
                    ))}
                </select>
              )}
            </fieldset>
          )}
          {edit && (
            <div class="row">
              <button class="primary">Save</button>
              {can("delete_document") && (
                <button type="button" class="danger" onClick={del}>
                  Delete
                </button>
              )}
            </div>
          )}
        </form>
        <div class="row">
          <button
            onClick={() =>
              attempt(() =>
                download(
                  `/api/documents/${id}/download/`,
                  doc.archived_file_name ? `${original.replace(/\.[^.]+$/, "")}.pdf` : original,
                ),
              )
            }
          >
            Download
          </button>
          <button onClick={() => attempt(() => download(`/api/documents/${id}/download/?original=true`, original))}>
            Download original
          </button>
          {can("add_sharelink") && <button onClick={share}>Share link</button>}
        </div>
        {shareUrl && (
          <p>
            <input
              class="share"
              readOnly
              value={shareUrl}
              onFocus={(e) => (e.target as HTMLInputElement).select()}
              aria-label="Share link"
            />
          </p>
        )}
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
        <details>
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
              <button onClick={addNote}>Add</button>
            </div>
          )}
        </details>
        <details>
          <summary>Content</summary>
          <pre class="content">{doc.content || "(no text extracted)"}</pre>
        </details>
      </section>
    </div>
  );
}
