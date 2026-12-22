import { useState } from "preact/hooks";
import { api, type CustomField, type Entity, type SavedView } from "../api";
import { CF_TYPES } from "../cf";
import { viewHref } from "../rules";
import {
  can,
  correspondents,
  customFields,
  dashboardViews,
  docTypes,
  loadEntities,
  loadViews,
  savedViews,
  setDashboardViews,
  storagePaths,
  tags,
} from "../session";
import { ShareLinks } from "../sharing";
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
            <th>On dashboard</th>
            <th></th>
          </tr>
        </thead>
        <tbody>
          {rows.map((v) => (
            <tr key={v.id}>
              <td>
                <Link href={viewHref(v)}>{v.name}</Link>
              </td>
              <td>
                <input
                  type="checkbox"
                  aria-label={`Show ${v.name} on the dashboard`}
                  checked={dashboardViews().includes(v.id)}
                  onChange={(e) => {
                    const on = (e.target as HTMLInputElement).checked;
                    const rest = dashboardViews().filter((x) => x !== v.id);
                    void attempt(() => setDashboardViews(on ? [...rest, v.id] : rest));
                  }}
                />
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
              <td colspan={3} class="muted">
                {savedViews.value.length ? "Nothing here." : "No saved views. Use “Save view” in the document list."}
              </td>
            </tr>
          )}
        </tbody>
      </table>
    </div>
  );
}

type FieldDraft = Partial<CustomField> & { options: { id?: string; label: string }[]; currency: string };

function CustomFields({ filter }: { filter: string }) {
  const [edit, setEdit] = useState<FieldDraft | null>(null);
  const rows = customFields.value.filter((f) => f.name.toLowerCase().includes(filter.toLowerCase()));
  const save = () =>
    attempt(async () => {
      if (!edit) return;
      const options = edit.options.map((o) => ({ ...o, label: o.label.trim() })).filter((o) => o.label);
      if (edit.data_type === "select" && !options.length) return toast("Add at least one option", true);
      let extra: object | undefined;
      if (edit.data_type === "select") extra = { ...edit.extra_data, select_options: options };
      if (edit.data_type === "monetary")
        extra = { ...edit.extra_data, default_currency: edit.currency.trim().toUpperCase() || null };
      const json = { name: edit.name?.trim(), data_type: edit.data_type, ...(extra && { extra_data: extra }) };
      await api(edit.id ? `/api/custom_fields/${edit.id}/` : "/api/custom_fields/", {
        method: edit.id ? "PATCH" : "POST",
        json,
      });
      setEdit(null);
      await loadEntities();
      toast("Saved");
    });
  const del = (f: CustomField) =>
    confirm(
      `Delete the field “${f.name}”?${f.document_count ? ` Its value is removed from ${f.document_count} document(s).` : ""}`,
    ) &&
    attempt(async () => {
      await api(`/api/custom_fields/${f.id}/`, { method: "DELETE" });
      await loadEntities();
      toast("Deleted");
    });
  const setOption = (i: number, label: string) =>
    edit && setEdit({ ...edit, options: edit.options.map((o, n) => (n === i ? { ...o, label } : o)) });
  return (
    <>
      {can("add_customfield") && (
        <div class="row">
          <button
            class="primary"
            onClick={() => setEdit({ name: "", data_type: "string", options: [{ label: "" }], currency: "" })}
          >
            New custom field
          </button>
        </div>
      )}
      <div class="table">
        <table>
          <thead>
            <tr>
              <th>Name</th>
              <th>Type</th>
              <th>Documents</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            {rows.map((f) => (
              <tr key={f.id}>
                <td>{f.name}</td>
                <td>{CF_TYPES[f.data_type] ?? f.data_type}</td>
                <td>
                  <Link href={`/documents?cf=${encodeURIComponent(JSON.stringify([f.id, "exists", true]))}`}>
                    {f.document_count}
                  </Link>
                </td>
                <td class="right">
                  {can("change_customfield") && (
                    <button
                      onClick={() =>
                        setEdit({
                          ...f,
                          options: f.extra_data?.select_options ?? [],
                          currency: f.extra_data?.default_currency ?? "",
                        })
                      }
                    >
                      Edit
                    </button>
                  )}{" "}
                  {can("delete_customfield") && (
                    <button class="danger" onClick={() => del(f)}>
                      Delete
                    </button>
                  )}
                </td>
              </tr>
            ))}
            {!rows.length && (
              <tr>
                <td colspan={4} class="muted">
                  {customFields.value.length ? "Nothing here." : "No custom fields yet."}
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
      {edit && (
        <Modal title={edit.id ? "Edit custom field" : "New custom field"} onClose={() => setEdit(null)}>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void save();
            }}
          >
            <label>
              Name
              <input
                type="text"
                required
                maxLength={128}
                value={edit.name}
                onInput={(e) => setEdit({ ...edit, name: (e.target as HTMLInputElement).value })}
              />
            </label>
            <label>
              Type{edit.id && " (cannot be changed later)"}
              <select
                value={edit.data_type}
                disabled={!!edit.id}
                onChange={(e) => setEdit({ ...edit, data_type: (e.target as HTMLSelectElement).value })}
              >
                {Object.entries(CF_TYPES).map(([k, l]) => (
                  <option key={k} value={k}>
                    {l}
                  </option>
                ))}
              </select>
            </label>
            {edit.data_type === "monetary" && (
              <label>
                Usual currency
                <input
                  type="text"
                  value={edit.currency}
                  placeholder="EUR"
                  pattern="[A-Za-z]{3}"
                  title="Three letters, like EUR"
                  onInput={(e) => setEdit({ ...edit, currency: (e.target as HTMLInputElement).value })}
                />
              </label>
            )}
            {edit.data_type === "select" && (
              <fieldset>
                <legend>Options</legend>
                {edit.options.map((o, i) => (
                  <div class="row" key={o.id ?? `new${i}`}>
                    <input
                      type="text"
                      value={o.label}
                      aria-label={`Option ${i + 1}`}
                      onInput={(e) => setOption(i, (e.target as HTMLInputElement).value)}
                    />
                    <button
                      type="button"
                      aria-label={`Remove option ${i + 1}`}
                      onClick={() => setEdit({ ...edit, options: edit.options.filter((_, n) => n !== i) })}
                    >
                      ×
                    </button>
                  </div>
                ))}
                <button type="button" onClick={() => setEdit({ ...edit, options: [...edit.options, { label: "" }] })}>
                  Add option
                </button>
                {edit.id && <p class="muted">Documents with a removed option no longer show a choice.</p>}
              </fieldset>
            )}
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

/** Tabs that are not one of the matching kinds above. */
const OTHER = [
  { key: "views", label: "Saved views", perm: "view_savedview" },
  { key: "fields", label: "Custom fields", perm: "view_customfield" },
  { key: "links", label: "Share links", perm: "view_sharelink" },
] as const;

export default function Manage() {
  const [kind, setKind] = useState<(typeof KINDS)[number]>(KINDS[0]);
  const [other, setOther] = useState<(typeof OTHER)[number]["key"] | null>(null);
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
            aria-selected={!other && k === kind}
            class={!other && k === kind ? "on" : ""}
            onClick={() => {
              setKind(k);
              setOther(null);
              setFilter("");
            }}
          >
            {k.label}
          </button>
        ))}
        {OTHER.filter((o) => can(o.perm)).map((o) => (
          <button
            key={o.key}
            role="tab"
            aria-selected={other === o.key}
            class={other === o.key ? "on" : ""}
            onClick={() => {
              setOther(o.key);
              setFilter("");
            }}
          >
            {o.label}
          </button>
        ))}
      </div>
      <div class="row">
        <input
          type="search"
          placeholder="Filter…"
          value={filter}
          onInput={(e) => setFilter((e.target as HTMLInputElement).value)}
          aria-label="Filter"
        />
        {!other && can(`add_${kind.perm}`) && (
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
      {other === "views" && <Views filter={filter} />}
      {other === "fields" && <CustomFields filter={filter} />}
      {other === "links" && <ShareLinks filter={filter} />}
      {!other && (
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
