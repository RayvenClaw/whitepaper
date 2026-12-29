import type { ComponentChildren } from "preact";
import { useState } from "preact/hooks";
import { api, type CustomField, type Entity, type SavedView } from "../api";
import { CF_TYPES } from "../cf";
import { changes } from "../changes";
import { has } from "../names";
import { prefs, setPrefs } from "../prefs";
import { useOnce } from "../repeat";
import { navigate } from "../router";
import { viewHref } from "../rules";
import {
  can,
  correspondents,
  customFields,
  dashboardViews,
  docTypes,
  loadEntities,
  loaded,
  loadViews,
  savedViews,
  setDashboardViews,
  storagePaths,
  tags,
} from "../session";
import { ShareLinks } from "../sharing";
import { attempt, errMsg, Head, Link, Modal, SortHead, Tabs, toast } from "../ui";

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

const NONE = 0;
const AUTO = 6;
/** These are found by themselves unless somebody says otherwise. A document has one of each, so a wrong one is easily seen. */
const ITSELF = ["correspondents", "document_types"];
/** How the server gives it to new documents. A rule without words is none. */
const howOf = (kind: string, { match, matching_algorithm: how }: Pick<Entity, "match" | "matching_algorithm">) => {
  if (how === NONE || how === AUTO || match.trim()) return how;
  return ITSELF.includes(kind) ? AUTO : NONE;
};

/** `list` comes sorted by name. */
const inOrder = <T extends { document_count: number }>(list: T[], order: string): T[] => {
  if (order === "name") return list;
  if (order === "-name") return [...list].reverse();
  const turn = order === "-count" ? -1 : 1;
  return [...list].sort((a, b) => turn * (a.document_count - b.document_count));
};

type Filter = { filter: string; onFilter: (f: string) => void };
/** Above each list: looking for something in it, and making something new. */
const Bar = ({ filter, onFilter, children }: Filter & { children?: ComponentChildren }) => (
  <div class="row">
    <input
      type="search"
      placeholder="Filter…"
      value={filter}
      onInput={(e) => onFilter(e.currentTarget.value)}
      aria-label="Filter"
    />
    {children}
  </div>
);

/** Why a list is empty: still on its way, nothing fits the filter, or there is `none`. */
const Empty = ({ any, none }: { any: boolean; none: string }) => (
  <>{!loaded.value ? "Loading…" : any ? "Nothing here is called that." : none}</>
);

/** Views are made and changed with the document list's filters, so here they are only opened, shown, renamed and removed. */
function Views({ filter, onFilter }: Filter) {
  const rows = savedViews.value.filter((v) => has(v.name, filter));
  const del = (v: SavedView) =>
    confirm(`Delete the view “${v.name}”? The documents in it are not touched.`) &&
    attempt(async () => {
      await api(`/api/saved_views/${v.id}/`, { method: "DELETE" });
      await loadViews();
      toast("Deleted");
    });
  const rename = (v: SavedView) => {
    const name = prompt("Name of the view", v.name)?.trim();
    if (!name || name === v.name) return;
    void attempt(async () => {
      await api(`/api/saved_views/${v.id}/`, { method: "PATCH", json: { name } });
      await loadViews();
      toast("Renamed");
    });
  };
  return (
    <>
      <Bar filter={filter} onFilter={onFilter} />
      <div class="table">
        <table class="stack">
          <thead>
            <tr>
              <th>Name</th>
              <th>In the menu</th>
              <th>On the dashboard</th>
              <th>
                <span class="sr">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {rows.map((v) => (
              <tr key={v.id}>
                <td>
                  <Link href={viewHref(v)}>{v.name}</Link>
                </td>
                <td data-label="In the menu">
                  <input
                    type="checkbox"
                    aria-label={`Show ${v.name} in the menu`}
                    checked={!prefs().hiddenViews.includes(v.id)}
                    onChange={(e) => {
                      const rest = prefs().hiddenViews.filter((x) => x !== v.id);
                      void attempt(() => setPrefs({ hiddenViews: e.currentTarget.checked ? rest : [...rest, v.id] }));
                    }}
                  />
                </td>
                <td data-label="On the dashboard">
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
                  {v.user_can_change && can("change_savedview") && <button onClick={() => rename(v)}>Rename</button>}{" "}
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
                <td colspan={4} class="muted">
                  <Empty
                    any={savedViews.value.length > 0}
                    none="No saved views. Use “Save view” in the document list."
                  />
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
    </>
  );
}

type FieldDraft = Partial<CustomField> & { options: { id?: string; label: string }[]; currency: string };

function CustomFields({ filter, onFilter }: Filter) {
  const [edit, setEdit] = useState<FieldDraft | null>(null);
  const [order, setOrder] = useState("name");
  const rows = inOrder(customFields.value, order).filter((f) => has(f.name, filter));
  const save = useOnce(() =>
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
    }),
  );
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
      <Bar filter={filter} onFilter={onFilter}>
        {can("add_customfield") && (
          <button
            class="primary"
            onClick={() => setEdit({ name: "", data_type: "string", options: [{ label: "" }], currency: "" })}
          >
            New custom field
          </button>
        )}
      </Bar>
      <div class="table">
        <table class="stack">
          <thead>
            <tr>
              <SortHead by="name" order={order} onOrder={setOrder}>
                Name
              </SortHead>
              <th>Type</th>
              <SortHead by="count" first="-count" order={order} onOrder={setOrder}>
                Documents
              </SortHead>
              <th>
                <span class="sr">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {rows.map((f) => (
              <tr key={f.id}>
                <td>{f.name}</td>
                <td data-label="Type">{CF_TYPES[f.data_type] ?? f.data_type}</td>
                <td data-label="Documents">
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
                  <Empty any={customFields.value.length > 0} none="No custom fields yet." />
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
  { key: "fields", label: "Custom fields", perm: "view_customfield" },
  { key: "views", label: "Saved views", perm: "view_savedview" },
  { key: "links", label: "Share links", perm: "view_sharelink" },
] as const;

/** `part`: the list to show, from the address (/manage/tags). */
export default function Manage({ part }: { part?: string }) {
  const others = OTHER.filter((o) => can(o.perm));
  const kinds = KINDS.filter((k) => can(`view_${k.perm}`));
  const other = (others.find((o) => o.key === part) ?? (kinds.length ? undefined : others[0]))?.key;
  const kind = kinds.find((k) => k.key === part) ?? kinds[0] ?? KINDS[0];
  const [edit, setEdit] = useState<Partial<Entity> | null>(null);
  const [was, setWas] = useState<Entity>();
  const [filter, setFilter] = useState("");
  const [order, setOrder] = useState(prefs().byUse ? "-count" : "name");
  const rows = inOrder(kind.list.value, order).filter((e) => has(e.name, filter));
  const save = useOnce(async () => {
    if (!edit) return;
    try {
      // only what was changed here: the rest may have been changed elsewhere since this list was loaded
      if (edit.id) await api(`/api/${kind.key}/${edit.id}/`, { method: "PATCH", json: changes(was ?? {}, edit) });
      else await api(`/api/${kind.key}/`, { method: "POST", json: edit });
      setEdit(null);
      await loadEntities();
      toast("Saved");
    } catch (e) {
      toast(errMsg(e), true);
    }
  });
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
      <Head title="Manage" />
      <Tabs
        label="What to manage"
        tabs={[...kinds, ...others].map((t) => [t.key, t.label] as const)}
        value={other ?? kind.key}
        onChange={(k) => {
          setFilter("");
          navigate(`/manage/${k}`);
        }}
      />
      {other === "views" && <Views filter={filter} onFilter={setFilter} />}
      {other === "fields" && <CustomFields filter={filter} onFilter={setFilter} />}
      {other === "links" && (
        <>
          <Bar filter={filter} onFilter={setFilter} />
          <ShareLinks filter={filter} />
        </>
      )}
      {!other && (
        <Bar filter={filter} onFilter={setFilter}>
          {can(`add_${kind.perm}`) && (
            <button
              class="primary"
              onClick={() =>
                setEdit({
                  name: "",
                  match: "",
                  matching_algorithm: ITSELF.includes(kind.key) ? AUTO : 1,
                  is_insensitive: true,
                  ...(kind.key === "tags" && { color: "#a6cee3" }),
                })
              }
            >
              New {kind.one}
            </button>
          )}
        </Bar>
      )}
      {!other && (
        <div class="table">
          <table class="stack">
            <thead>
              <tr>
                <SortHead by="name" order={order} onOrder={setOrder}>
                  Name
                </SortHead>
                <th>Matching</th>
                <SortHead by="count" first="-count" order={order} onOrder={setOrder}>
                  Documents
                </SortHead>
                <th>
                  <span class="sr">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map((e) => (
                <tr key={e.id}>
                  <td>
                    <span class={e.color ? "dotted" : ""}>
                      {e.color && <span class="dot" style={{ background: e.color }} />}
                      <span>
                        {e.name}
                        {e.is_inbox_tag && <span class="badge">inbox</span>}
                      </span>
                    </span>
                  </td>
                  <td data-label="Matching">
                    {ALGO[howOf(kind.key, e)]}
                    {![NONE, AUTO].includes(howOf(kind.key, e)) && `: ${e.match}`}
                  </td>
                  <td data-label="Documents">
                    <Link href={`/documents?${kind.filter}=${e.id}`}>{e.document_count}</Link>
                  </td>
                  <td class="right">
                    {can(`change_${kind.perm}`) && (
                      <button
                        onClick={() => {
                          setWas(e);
                          setEdit(ITSELF.includes(kind.key) ? { ...e, matching_algorithm: howOf(kind.key, e) } : e);
                        }}
                      >
                        Edit
                      </button>
                    )}{" "}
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
                    <Empty any={kind.list.value.length > 0} none={`No ${kind.label.toLowerCase()} yet.`} />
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
              field("path", "Path template, like {{ created_year }}/{{ correspondent }}/{{ title }}")}
            <label>
              Give it to new documents by
              <select
                value={edit.matching_algorithm}
                onChange={(e) =>
                  setEdit({ ...edit, matching_algorithm: Number((e.target as HTMLSelectElement).value) })
                }
              >
                {ALGO.map((a, i) => (
                  <option key={a} value={i}>
                    {a}
                  </option>
                ))}
              </select>
            </label>
            {edit.matching_algorithm === AUTO ? (
              <p class="muted">
                {kind.key === "correspondents"
                  ? "Found by its name in the text, and by what the documents that have it already have in common."
                  : "Learns from the documents that have it already, from three on."}
              </p>
            ) : (
              edit.matching_algorithm !== 0 && (
                <>
                  {field("match", "Text to look for in new documents")}
                  <label class="inline">
                    <input
                      type="checkbox"
                      checked={!!edit.is_insensitive}
                      onChange={(e) => setEdit({ ...edit, is_insensitive: (e.target as HTMLInputElement).checked })}
                    />
                    Upper and lower case are the same
                  </label>
                </>
              )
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
