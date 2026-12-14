import { useEffect, useState } from "preact/hooks";
import { api, blobUrl, download, type Doc } from "../api";
import { navigate } from "../router";
import { can, correspondents, docTypes, loadEntities, storagePaths, tags } from "../session";
import { errMsg, fmtDate, toast } from "../ui";

export default function DocDetail({ id }: { id: number }) {
  const [doc, setDoc] = useState<Doc>();
  const [form, setForm] = useState<Partial<Doc>>({});
  const [src, setSrc] = useState<string>();
  const [mime, setMime] = useState("application/pdf");
  const [note, setNote] = useState("");
  const [shareUrl, setShareUrl] = useState("");

  const load = () => api<Doc>(`/api/documents/${id}/`).then((d) => { setDoc(d); setForm({ title: d.title, created: d.created_date, correspondent: d.correspondent, document_type: d.document_type, storage_path: d.storage_path, tags: d.tags, archive_serial_number: d.archive_serial_number }); }).catch((e) => toast(errMsg(e), true));
  useEffect(() => { void load(); }, [id]);
  useEffect(() => {
    if (!doc) return;
    blobUrl(`/api/documents/${id}/preview/`).then(setSrc).catch(() => {});
    setMime(doc.archived_file_name || !doc.mime_type.startsWith("image/") ? "application/pdf" : doc.mime_type);
  }, [doc?.id]);

  if (!doc) return <p class="muted">Loading…</p>;
  const edit = doc.user_can_change && can("change_document");
  const set = <K extends keyof Doc>(k: K, v: Doc[K] | null) => setForm({ ...form, [k]: v });
  const num = (v: string) => (v === "" ? null : Number(v));
  const save = async () => {
    try { setDoc(await api<Doc>(`/api/documents/${id}/`, { method: "PATCH", json: form })); toast("Saved"); } catch (e) { toast(errMsg(e), true); }
  };
  const del = async () => {
    if (!confirm("Move this document to the trash?")) return;
    try { await api(`/api/documents/${id}/`, { method: "DELETE" }); navigate("/documents"); } catch (e) { toast(errMsg(e), true); }
  };
  const addNote = async () => {
    if (!note.trim()) return;
    try { const notes = await api<Doc["notes"]>(`/api/documents/${id}/notes/`, { method: "POST", json: { note } }); setDoc({ ...doc, notes }); setNote(""); } catch (e) { toast(errMsg(e), true); }
  };
  const delNote = async (nid: number) => { const notes = await api<Doc["notes"]>(`/api/documents/${id}/notes/?id=${nid}`, { method: "DELETE" }); setDoc({ ...doc, notes }); };
  const share = async () => {
    try { const s = await api<{ slug: string }>("/api/share_links/", { method: "POST", json: { document: id, file_version: "archive" } }); setShareUrl(`${location.origin}/share/${s.slug}`); } catch (e) { toast(errMsg(e), true); }
  };
  const newEntity = async (kind: "tags" | "correspondents" | "document_types") => {
    const name = prompt("Name"); if (!name) return;
    try { const e = await api<{ id: number }>(`/api/${kind}/`, { method: "POST", json: { name } }); await loadEntities(); if (kind === "tags") set("tags", [...(form.tags ?? []), e.id]); else if (kind === "correspondents") set("correspondent", e.id); else set("document_type", e.id); } catch (e) { toast(errMsg(e), true); }
  };
  const sel = (label: string, value: number | null | undefined, list: { id: number; name: string }[], on: (v: number | null) => void, add?: () => void) => (
    <label>{label}<span class="row"><select value={value ?? ""} disabled={!edit} onChange={(e) => on(num((e.target as HTMLSelectElement).value))}><option value="">—</option>{list.map((l) => <option value={l.id}>{l.name}</option>)}</select>{add && edit && <button type="button" title={`New ${label.toLowerCase()}`} onClick={add}>+</button>}</span></label>
  );

  return (
    <div class="detail">
      <section class="preview">
        {src ? (mime.startsWith("image/") ? <img src={src} alt={doc.title} /> : <iframe src={src} title={doc.title} />) : <p class="muted">Loading preview…</p>}
      </section>
      <section class="meta">
        <h1>{doc.title}</h1>
        <form onSubmit={(e) => { e.preventDefault(); void save(); }}>
          <label>Title<input value={form.title ?? ""} disabled={!edit} maxLength={128} onInput={(e) => set("title", (e.target as HTMLInputElement).value)} /></label>
          <label>Created<input type="date" value={form.created ?? ""} disabled={!edit} onInput={(e) => set("created", (e.target as HTMLInputElement).value)} /></label>
          <label>Archive serial number<input type="number" value={form.archive_serial_number ?? ""} disabled={!edit} onInput={(e) => set("archive_serial_number", num((e.target as HTMLInputElement).value))} /></label>
          {sel("Correspondent", form.correspondent, correspondents.value, (v) => set("correspondent", v), () => newEntity("correspondents"))}
          {sel("Document type", form.document_type, docTypes.value, (v) => set("document_type", v), () => newEntity("document_types"))}
          {sel("Storage path", form.storage_path, storagePaths.value, (v) => set("storage_path", v))}
          <fieldset><legend>Tags <button type="button" title="New tag" disabled={!edit} onClick={() => newEntity("tags")}>+</button></legend>
            <div class="chips">{tags.value.map((t) => { const on = form.tags?.includes(t.id); return <button type="button" key={t.id} class={"chip" + (on ? " on" : "")} aria-pressed={!!on} disabled={!edit} style={on ? { background: t.color } : {}} onClick={() => set("tags", on ? form.tags!.filter((x) => x !== t.id) : [...(form.tags ?? []), t.id])}>{t.name}</button>; })}</div>
          </fieldset>
          {edit && <div class="row"><button class="primary">Save</button>{can("delete_document") && <button type="button" class="danger" onClick={del}>Delete</button>}</div>}
        </form>
        <div class="row actions">
          <button onClick={() => download(`/api/documents/${id}/download/`, doc.original_file_name?.replace(/\.[^.]+$/, "") + ".pdf")}>Download</button>
          <button onClick={() => download(`/api/documents/${id}/download/?original=true`, doc.original_file_name ?? "document")}>Original</button>
          {can("add_sharelink") && <button onClick={share}>Share link</button>}
        </div>
        {shareUrl && <p><input readOnly value={shareUrl} onFocus={(e) => (e.target as HTMLInputElement).select()} aria-label="Share link" /></p>}
        <dl><dt>Added</dt><dd>{fmtDate(doc.added)}</dd><dt>Pages</dt><dd>{doc.page_count ?? "?"}</dd><dt>File</dt><dd>{doc.original_file_name} ({doc.mime_type})</dd></dl>
        <details><summary>Notes ({doc.notes.length})</summary>
          {doc.notes.map((n) => <div class="note" key={n.id}><p>{n.note}</p><small>{n.user?.username} · {fmtDate(n.created)}</small>{edit && <button onClick={() => delNote(n.id)} aria-label="Delete note">×</button>}</div>)}
          {edit && <div class="row"><textarea value={note} onInput={(e) => setNote((e.target as HTMLTextAreaElement).value)} placeholder="Add a note" /><button onClick={addNote}>Add</button></div>}
        </details>
        <details><summary>Content</summary><pre class="content">{doc.content || "(no text extracted)"}</pre></details>
      </section>
    </div>
  );
}
