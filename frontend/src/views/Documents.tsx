import { useEffect, useRef, useState } from "preact/hooks";
import { ApiError, api, type Doc, download, type Entity, type Page, qs } from "../api";
import { CfInput } from "../cf";
import { ActiveFilters, addId, MoreFilters } from "../filters";
import { type Column, prefs, sorted } from "../prefs";
import { navigate, params } from "../router";
import { type Filters, toApi, toRules, viewHref } from "../rules";
import {
  can,
  correspondents,
  customFields,
  docTypes,
  loadViews,
  nameOf,
  queue,
  savedViews,
  storagePaths,
  tags,
} from "../session";
import { Permissions } from "../sharing";
import { attempt, errMsg, fmtDate, Link, Modal, Pager, Thumb, toast } from "../ui";

const SIZE = 25;
const ORDER: [string, string][] = [
  ["-created", "Created (newest)"],
  ["created", "Created (oldest)"],
  ["-added", "Added (newest)"],
  ["added", "Added (oldest)"],
  ["title", "Title"],
  ["correspondent__name", "Correspondent"],
  ["-score", "Relevance"],
];

export default function Documents({ path }: { path: string }) {
  const p = params(path);
  const page = Number(p.get("page") ?? 1);
  const shows = (c: Column) => !prefs().hiddenColumns.includes(c);
  const [data, setData] = useState<Page<Doc>>();
  const [sel, setSel] = useState<Set<number>>(new Set());
  const [q, setQ] = useState(p.get("query") ?? "");
  const [busy, setBusy] = useState(false);
  const [dialog, setDialog] = useState<"permissions" | "field" | "merge" | null>(null);
  const [words, setWords] = useState<string[]>([]);
  const f: Filters = {
    query: p.get("query") ?? "",
    tag: p.get("tag") ?? "",
    notag: p.get("notag") ?? "",
    correspondent: p.get("correspondent") ?? "",
    type: p.get("type") ?? "",
    storage: p.get("storage") ?? "",
    inbox: p.get("inbox") ?? "",
    from: p.get("from") ?? "",
    to: p.get("to") ?? "",
    cf: p.get("cf") ?? "",
    extra: p.get("extra") ?? "",
  };
  /** "Similar to" a document id. */
  const similar = p.get("more") ?? "";
  // only an order the user chose is in the address: otherwise a search sorts by relevance, a plain list by date
  const chosen = p.get("ordering") ?? "";
  const ranked = !!(f.query || similar);
  const ordering =
    chosen && (ranked || chosen !== "-score") ? chosen : ranked ? "-score" : prefs().ordering || "-created";
  const [more, setMore] = useState(!!(f.from || f.to || f.notag || f.cf));

  // a saved view, the menu or the Back button changes the query without this page being opened anew
  useEffect(() => setQ(f.query), [f.query]);

  // an old link to a saved view translates its rules into the regular filter URL
  const viewId = p.get("view");
  useEffect(() => {
    if (!viewId) return;
    const v = savedViews.value.find((x) => x.id === Number(viewId));
    if (v) navigate(viewHref(v), true);
  }, [viewId, savedViews.value.length]);
  const saveView = async () => {
    const name = prompt("Name for this view");
    if (!name) return;
    const desc = ordering.startsWith("-");
    try {
      await api("/api/saved_views/", {
        method: "POST",
        json: {
          name,
          sort_field: ordering.replace(/^-/, ""),
          sort_reverse: desc,
          filter_rules: toRules(f),
          show_in_sidebar: true,
          show_on_dashboard: false,
        },
      });
      await loadViews();
      toast("View saved");
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const set = (patch: Record<string, string>) =>
    navigate(`/documents?${qs({ ...f, more: similar, ordering: chosen, ...patch, page: patch.page ?? "" })}`);
  // complete the word being typed
  useEffect(() => {
    const term = q.match(/[\p{L}\p{N}]{2,}$/u)?.[0];
    if (!term || q === f.query) return setWords([]);
    let on = true;
    const t = setTimeout(() => {
      api<string[]>(`/api/search/autocomplete/?${qs({ term, limit: 8 })}`)
        .then((r) => on && setWords(r.map((w) => q.slice(0, -term.length) + w)))
        .catch(() => {});
    }, 200);
    return () => {
      on = false;
      clearTimeout(t);
    };
  }, [q]);
  const request = useRef(0);
  const load = () => {
    // only the newest request counts: a slow answer must not replace a later one
    const id = ++request.current;
    const newest = () => id === request.current;
    setBusy(true);
    api<Page<Doc>>(
      "/api/documents/?" +
        qs({
          ...toApi(f),
          more_like_id: similar,
          ordering,
          page,
          page_size: SIZE,
          truncate_content: true,
        }),
    )
      .then((r) => {
        if (!newest()) return;
        setData(r);
        // very long results come without the list of all ids
        queue.value = { ids: r.all?.length ? r.all : r.results.map((d) => d.id), href: path };
        setSel(new Set());
      })
      .catch((e) => {
        if (!newest()) return;
        // the last page is gone, e.g. after deleting everything on it
        if (e instanceof ApiError && e.status === 404 && page > 1) set({ page: String(page - 1) });
        else toast(errMsg(e), true);
      })
      .finally(() => newest() && setBusy(false));
  };
  useEffect(load, [path]);

  const bulk = async (method: string, parameters: Record<string, unknown> = {}) => {
    try {
      await api("/api/documents/bulk_edit/", { method: "POST", json: { documents: [...sel], method, parameters } });
      toast("Done");
      load();
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const zip = () =>
    attempt(() =>
      download("/api/documents/bulk_download/", "documents.zip", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ documents: [...sel], content: "archive", compression: "deflated" }),
      }),
    );
  const toggle = (id: number) => {
    const n = new Set(sel);
    n.has(id) ? n.delete(id) : n.add(id);
    setSel(n);
  };

  return (
    <>
      <h1>Documents</h1>
      <form
        class="filters"
        onSubmit={(e) => {
          e.preventDefault();
          set({ query: q, page: "" });
        }}
        role="search"
      >
        <input
          type="search"
          placeholder="Search…  (title:foo  “exact phrase”  inv*)"
          value={q}
          onInput={(e) => setQ((e.target as HTMLInputElement).value)}
          aria-label="Search"
          list="search-words"
          autocomplete="off"
        />
        <datalist id="search-words">
          {words.map((w) => (
            <option key={w} value={w} />
          ))}
        </datalist>
        <select
          aria-label="Tag"
          value=""
          onChange={(e) => {
            const el = e.target as HTMLSelectElement;
            if (el.value) set({ tag: el.value === "none" ? "none" : addId(f.tag, el.value) });
            el.value = "";
          }}
        >
          <option value="">{f.tag ? "Add tag…" : "Any tag"}</option>
          <option value="none">Without any tag</option>
          {tags.value.map((t) => (
            <option value={t.id}>{t.name}</option>
          ))}
        </select>
        <select
          aria-label="Correspondent"
          value={f.correspondent}
          onChange={(e) => set({ correspondent: (e.target as HTMLSelectElement).value })}
        >
          <option value="">Any correspondent</option>
          <option value="none">Without correspondent</option>
          {correspondents.value.map((t) => (
            <option value={t.id}>{t.name}</option>
          ))}
        </select>
        <select
          aria-label="Document type"
          value={f.type}
          onChange={(e) => set({ type: (e.target as HTMLSelectElement).value })}
        >
          <option value="">Any type</option>
          <option value="none">Without type</option>
          {docTypes.value.map((t) => (
            <option value={t.id}>{t.name}</option>
          ))}
        </select>
        {(storagePaths.value.length > 0 || f.storage) && (
          <select
            aria-label="Storage path"
            value={f.storage}
            onChange={(e) => set({ storage: (e.target as HTMLSelectElement).value })}
          >
            <option value="">Any storage path</option>
            <option value="none">Without storage path</option>
            {storagePaths.value.map((t) => (
              <option value={t.id}>{t.name}</option>
            ))}
          </select>
        )}
        <select
          aria-label="Sort"
          value={ordering}
          onChange={(e) => set({ ordering: (e.target as HTMLSelectElement).value })}
        >
          {/* a saved view may sort by a field this list does not offer */}
          {!ORDER.some(([v]) => v === ordering) && <option value={ordering}>{ordering.replace(/^-/, "")}</option>}
          {ORDER.filter(([v]) => ranked || v !== "-score").map(([v, l]) => (
            <option value={v}>{l}</option>
          ))}
        </select>
        <label class="inline">
          <input
            type="checkbox"
            checked={f.inbox === "true"}
            onChange={(e) => set({ inbox: (e.target as HTMLInputElement).checked ? "true" : "" })}
          />
          Inbox
        </label>
        <button class="primary">Search</button>
        <button type="button" aria-expanded={more} onClick={() => setMore(!more)}>
          More filters
        </button>
        {can("add_savedview") && (
          <button type="button" onClick={saveView} title="Save the current filters as a view">
            Save view
          </button>
        )}
      </form>
      {more && <MoreFilters key={f.cf} f={f} set={set} />}
      <ActiveFilters f={f} more={similar} set={set} />
      {sel.size > 0 && (
        <div class="bulk" role="toolbar" aria-label="Bulk actions">
          <b>{sel.size} selected</b>
          {can("change_document") && (
            <>
              <Pick label="Add tag" list={tags.value} on={(tag) => bulk("add_tag", { tag })} />
              <Pick label="Remove tag" list={tags.value} on={(tag) => bulk("remove_tag", { tag })} />
              <Pick
                label="Set correspondent"
                list={correspondents.value}
                none="No correspondent"
                on={(correspondent) => bulk("set_correspondent", { correspondent })}
              />
              <Pick
                label="Set type"
                list={docTypes.value}
                none="No type"
                on={(document_type) => bulk("set_document_type", { document_type })}
              />
              {storagePaths.value.length > 0 && (
                <Pick
                  label="Set storage path"
                  list={storagePaths.value}
                  none="No storage path"
                  on={(storage_path) => bulk("set_storage_path", { storage_path })}
                />
              )}
              {customFields.value.length > 0 && <button onClick={() => setDialog("field")}>Custom field…</button>}
              {sel.size > 1 && can("add_document") && <button onClick={() => setDialog("merge")}>Merge…</button>}
              <button onClick={() => setDialog("permissions")}>Permissions…</button>
              <button
                onClick={() =>
                  confirm(`Read the text of ${sel.size} document(s) again? The text stored now is replaced.`) &&
                  bulk("reprocess")
                }
              >
                Read text again
              </button>
            </>
          )}
          <button onClick={zip}>Download ZIP</button>
          {can("delete_document") && (
            <button class="danger" onClick={() => confirm(`Move ${sel.size} document(s) to trash?`) && bulk("delete")}>
              Delete
            </button>
          )}
        </div>
      )}
      {dialog === "permissions" && <Permissions ids={[...sel]} onClose={() => setDialog(null)} onSaved={load} />}
      {dialog === "field" && (
        <FieldDialog
          count={sel.size}
          onClose={() => setDialog(null)}
          onApply={(parameters) => {
            setDialog(null);
            void bulk("modify_custom_fields", parameters);
          }}
        />
      )}
      {dialog === "merge" && (
        <MergeDialog
          // in the order they were ticked
          docs={[...sel].map((id) => data!.results.find((d) => d.id === id)!)}
          onClose={() => setDialog(null)}
          onMerged={() => {
            setDialog(null);
            load();
          }}
        />
      )}
      <div class={busy ? "busy" : ""}>
        <div class="table">
          <table class="docs">
            <thead>
              <tr>
                <th class="check">
                  <input
                    type="checkbox"
                    aria-label="Select all"
                    checked={!!data && data.results.length > 0 && sel.size === data.results.length}
                    onChange={(e) =>
                      setSel(
                        (e.target as HTMLInputElement).checked ? new Set(data?.results.map((d) => d.id)) : new Set(),
                      )
                    }
                  />
                </th>
                {shows("preview") && <th></th>}
                <th>Title</th>
                {shows("correspondent") && <th>Correspondent</th>}
                {shows("type") && <th>Type</th>}
                {shows("tags") && <th>Tags</th>}
                <th>Created</th>
              </tr>
            </thead>
            <tbody>
              {data?.results.map((d) => (
                <tr key={d.id} class={sel.has(d.id) ? "sel" : ""}>
                  <td class="check">
                    <input
                      type="checkbox"
                      aria-label={`Select ${d.title}`}
                      checked={sel.has(d.id)}
                      onChange={() => toggle(d.id)}
                    />
                  </td>
                  {shows("preview") && (
                    <td>
                      <Thumb id={d.id} title="" />
                    </td>
                  )}
                  <td>
                    <Link href={`/documents/${d.id}`}>{d.title}</Link>
                    {d.__search_hit__ && (
                      <div class="hl" dangerouslySetInnerHTML={{ __html: sanitizeHl(d.__search_hit__.highlights) }} />
                    )}
                  </td>
                  {shows("correspondent") && <td>{nameOf(correspondents.value, d.correspondent)}</td>}
                  {shows("type") && <td>{nameOf(docTypes.value, d.document_type)}</td>}
                  {shows("tags") && (
                    <td>
                      {d.tags.map((t) => {
                        const tg = tags.value.find((x) => x.id === t);
                        return (
                          <span key={t} class="tag" style={{ background: tg?.color, color: tg?.text_color }}>
                            {tg?.name ?? `#${t}`}
                          </span>
                        );
                      })}
                    </td>
                  )}
                  <td class="nowrap">{fmtDate(d.created_date)}</td>
                </tr>
              ))}
              {data && !data.results.length && (
                <tr>
                  <td colspan={7} class="muted">
                    No documents match.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </div>
      {data && <Pager page={page} count={data.count} size={SIZE} onPage={(n) => set({ page: String(n) })} />}
    </>
  );
}

/** The server only emits <span class="match">; escape everything else. */
function sanitizeHl(s: string) {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/&lt;span class="match">/g, '<span class="match">')
    .replace(/&lt;\/span>/g, "</span>");
}

/** A menu that acts on choosing an entry. */
function Pick({
  label,
  list,
  none,
  on,
}: {
  label: string;
  list: Entity[];
  /** Offers taking the value away. */
  none?: string;
  on: (id: number | null) => void;
}) {
  return (
    <select
      aria-label={label}
      onChange={(e) => {
        const el = e.target as HTMLSelectElement;
        if (el.value) on(el.value === "none" ? null : Number(el.value));
        el.value = "";
      }}
    >
      <option value="">{label}…</option>
      {none && <option value="none">— {none} —</option>}
      {sorted(list).map((t) => (
        <option key={t.id} value={t.id}>
          {t.name}
        </option>
      ))}
    </select>
  );
}

function FieldDialog({
  count,
  onClose,
  onApply,
}: {
  count: number;
  onClose: () => void;
  onApply: (parameters: Record<string, unknown>) => void;
}) {
  const [field, setField] = useState(customFields.value[0].id);
  const [value, setValue] = useState<unknown>(null);
  const def = customFields.value.find((f) => f.id === field);
  const v = def?.data_type === "boolean" ? !!value : value;
  return (
    <Modal title={`Custom field on ${count} document${count === 1 ? "" : "s"}`} onClose={onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          onApply({ add_custom_fields: { [field]: v }, remove_custom_fields: [] });
        }}
      >
        <label>
          Field
          <select
            value={field}
            onChange={(e) => {
              setField(Number((e.target as HTMLSelectElement).value));
              setValue(null);
            }}
          >
            {customFields.value.map((f) => (
              <option key={f.id} value={f.id}>
                {f.name}
              </option>
            ))}
          </select>
        </label>
        <label>
          Value
          <CfInput key={field} def={def} value={value} onChange={setValue} />
        </label>
        <div class="row">
          <button class="primary">Set value</button>
          <button
            type="button"
            class="danger"
            onClick={() =>
              confirm(`Remove “${def?.name}” and its value from ${count} document(s)?`) &&
              onApply({ add_custom_fields: {}, remove_custom_fields: [field] })
            }
          >
            Remove field
          </button>
          <button type="button" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </Modal>
  );
}

function MergeDialog({ docs, onClose, onMerged }: { docs: Doc[]; onClose: () => void; onMerged: () => void }) {
  const [order, setOrder] = useState(docs);
  const [trash, setTrash] = useState(false);
  const [busy, setBusy] = useState(false);
  const up = (i: number) => {
    const n = [...order];
    [n[i - 1], n[i]] = [n[i], n[i - 1]];
    setOrder(n);
  };
  const merge = async () => {
    setBusy(true);
    await attempt(async () => {
      const documents = order.map((d) => d.id);
      await api("/api/documents/merge/", { method: "POST", json: { documents, delete_originals: trash } });
      toast("The merged document appears once it is processed");
      onMerged();
    });
    setBusy(false);
  };
  return (
    <Modal title="Merge documents" onClose={onClose}>
      <p class="muted">Creates one new PDF in this order. It takes its tags and details from the first document.</p>
      <ol class="order">
        {order.map((d, i) => (
          <li key={d.id}>
            <span>{d.title}</span>
            <button disabled={i === 0} onClick={() => up(i)} aria-label={`Move ${d.title} up`}>
              ↑
            </button>
          </li>
        ))}
      </ol>
      {can("delete_document") && (
        <label class="inline">
          <input type="checkbox" checked={trash} onChange={(e) => setTrash((e.target as HTMLInputElement).checked)} />
          Move the originals to the trash
        </label>
      )}
      <div class="row">
        <button class="primary" disabled={busy} onClick={merge}>
          Merge
        </button>
        <button onClick={onClose}>Cancel</button>
      </div>
    </Modal>
  );
}
