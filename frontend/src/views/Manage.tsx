import { useState } from "preact/hooks";
import { api, type Entity, type SavedView } from "../api";
import { viewHref } from "../rules";
import { can, correspondents, docTypes, loadEntities, loadViews, savedViews, storagePaths, tags } from "../session";
import { attempt, errMsg, Link, Modal, toast } from "../ui";

const KINDS = [
  { key: "tags", label: "Tags", one: "tag", filter: "tag", list: tags, perm: "tag" },
  {
    key: "correspondents",
    label: "Correspondents",
    one: "correspondent",
    filter: "correspondent",
    list: correspondents,
    perm: "correspondent",
  },
  {
    key: "document_types",
    label: "Document types",
    one: "document type",
    filter: "type",
    list: docTypes,
    perm: "documenttype",
  },
  {
    key: "storage_paths",
    label: "Storage paths",
    one: "storage path",
    filter: "storage",
    list: storagePaths,
    perm: "storagepath",
  },
] as const;
const ALGO = ["None", "Any word", "All words", "Exact", "Regular expression", "Fuzzy", "Auto"];

/** Views are created from the document list's filters, so here they are only opened and removed. */
function Views({ filter }: { filter: string }) {
  const rows = savedViews.value.filter((v) => v.name.toLowerCase().includes(filter.toLowerCase()));
  const del = (v: SavedView) =>
    confirm(`Delete the view “${v.name}”? The documents in it are not touched.`) &&
    attempt(async () => {
      await api(`/api/saved_views/${v.id}/`, { method: "DELETE" });
      await loadViews();
      toast("Deleted");
    });
  return (
    <div class="table">
      <table>
        <thead>
          <tr>
            <th>Name</th>
            <th></th>
          </tr>
        </thead>
        <tbody>
          {rows.map((v) => (
            <tr key={v.id}>
              <td>
                <Link href={viewHref(v)}>{v.name}</Link>
              </td>
              <td class="right">
                {v.user_can_change && can("delete_savedview") && (
                  <button class="danger" onClick={() => del(v)}>
                    Delete
                  </button>
                )}
              </td>
            </tr>
          ))}
          {!rows.length && (
            <tr>
              <td colspan={2} class="muted">
                {savedViews.value.length ? "Nothing here." : "No saved views. Use “Save view” in the document list."}
              </td>
            </tr>
          )}
        </tbody>
      </table>
    </div>
  );
}

export default function Manage() {
  const [kind, setKind] = useState<(typeof KINDS)[number]>(KINDS[0]);
  const [views, setViews] = useState(false);
  const [edit, setEdit] = useState<Partial<Entity> | null>(null);
  const [filter, setFilter] = useState("");
  const rows = kind.list.value.filter((e) => e.name.toLowerCase().includes(filter.toLowerCase()));
  const save = async () => {
    if (!edit) return;
    try {
      if (edit.id) await api(`/api/${kind.key}/${edit.id}/`, { method: "PATCH", json: edit });
      else await api(`/api/${kind.key}/`, { method: "POST", json: edit });
      setEdit(null);
      await loadEntities();
      toast("Saved");
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const del = async (e: Entity) => {
    if (!confirm(`Delete “${e.name}”? Documents keep existing; the link is removed.`)) return;
    try {
      await api(`/api/${kind.key}/${e.id}/`, { method: "DELETE" });
      await loadEntities();
      toast("Deleted");
    } catch (err) {
      toast(errMsg(err), true);
    }
  };
  const field = (k: keyof Entity, label: string) => (
    <label>
      {label}
      <input
        type="text"
        required={k === "name" || k === "path"}
        value={String(edit?.[k] ?? "")}
        onInput={(e) => setEdit({ ...edit, [k]: (e.target as HTMLInputElement).value })}
      />
    </label>
  );
  return (
    <>
      <h1>Manage</h1>
      <div class="tabs" role="tablist">
        {KINDS.map((k) => (
          <button
            role="tab"
            aria-selected={!views && k === kind}
            class={!views && k === kind ? "on" : ""}
            onClick={() => {
              setKind(k);
              setViews(false);
              setFilter("");
            }}
          >
            {k.label}
          </button>
        ))}
        {can("view_savedview") && (
          <button
            role="tab"
            aria-selected={views}
            class={views ? "on" : ""}
            onClick={() => {
              setViews(true);
              setFilter("");
            }}
          >
            Saved views
          </button>
        )}
      </div>
      <div class="row">
        <input
          type="search"
          placeholder="Filter…"
          value={filter}
          onInput={(e) => setFilter((e.target as HTMLInputElement).value)}
          aria-label="Filter"
        />
        {!views && can(`add_${kind.perm}`) && (
          <button
            class="primary"
            onClick={() =>
              setEdit({
                name: "",
                match: "",
                matching_algorithm: 1,
                is_insensitive: true,
                ...(kind.key === "tags" && { color: "#a6cee3" }),
              })
            }
          >
            New
          </button>
        )}
      </div>
      {views ? (
        <Views filter={filter} />
      ) : (
        <div class="table">
          <table>
            <thead>
              <tr>
                <th>Name</th>
                <th>Matching</th>
                <th>Documents</th>
                <th></th>
              </tr>
            </thead>
            <tbody>
              {rows.map((e) => (
                <tr key={e.id}>
                  <td>
                    {e.color && <span class="dot" style={{ background: e.color }} />}
                    {e.name}
                    {e.is_inbox_tag && <span class="badge">inbox</span>}
                  </td>
                  <td>
                    {ALGO[e.matching_algorithm]}
                    {e.match ? `: ${e.match}` : ""}
                  </td>
                  <td>
                    <Link href={`/documents?${kind.filter}=${e.id}`}>{e.document_count}</Link>
                  </td>
                  <td class="right">
                    {can(`change_${kind.perm}`) && <button onClick={() => setEdit(e)}>Edit</button>}{" "}
                    {can(`delete_${kind.perm}`) && (
                      <button class="danger" onClick={() => del(e)}>
                        Delete
                      </button>
                    )}
                  </td>
                </tr>
              ))}
              {!rows.length && (
                <tr>
                  <td colspan={4} class="muted">
                    Nothing here.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      )}
      {edit && (
        <Modal title={`${edit.id ? "Edit" : "New"} ${kind.one}`} onClose={() => setEdit(null)}>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void save();
            }}
          >
            {field("name", "Name")}
            {kind.key === "tags" && (
              <>
                <label>
                  Color
                  <input
                    type="color"
                    value={edit.color ?? "#a6cee3"}
                    onInput={(e) => setEdit({ ...edit, color: (e.target as HTMLInputElement).value })}
                  />
                </label>
                <label class="inline">
                  <input
                    type="checkbox"
                    checked={!!edit.is_inbox_tag}
                    onChange={(e) => setEdit({ ...edit, is_inbox_tag: (e.target as HTMLInputElement).checked })}
                  />
                  Inbox tag
                </label>
              </>
            )}
            {kind.key === "storage_paths" &&
              field("path", "Path template, e.g. {{ created_year }}/{{ correspondent }}/{{ title }}")}
            <label>
              Matching algorithm
              <select
                value={edit.matching_algorithm}
                onChange={(e) =>
                  setEdit({ ...edit, matching_algorithm: Number((e.target as HTMLSelectElement).value) })
                }
              >
                {ALGO.map((a, i) => (
                  <option value={i}>{a}</option>
                ))}
              </select>
            </label>
            {field("match", "Match pattern")}
            <label class="inline">
              <input
                type="checkbox"
                checked={!!edit.is_insensitive}
                onChange={(e) => setEdit({ ...edit, is_insensitive: (e.target as HTMLInputElement).checked })}
              />
              Case insensitive
            </label>
            <div class="row">
              <button class="primary">Save</button>
              <button type="button" onClick={() => setEdit(null)}>
                Cancel
              </button>
            </div>
          </form>
        </Modal>
      )}
    </>
  );
}
