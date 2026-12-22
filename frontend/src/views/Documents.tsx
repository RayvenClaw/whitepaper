import { useEffect, useRef, useState } from "preact/hooks";
import { ApiError, api, type Doc, download, type Page, qs } from "../api";
import { navigate, params } from "../router";
import { toRules, viewHref } from "../rules";
import { can, correspondents, docTypes, loadViews, nameOf, savedViews, storagePaths, tags } from "../session";
import { attempt, errMsg, fmtDate, Link, Pager, Thumb, toast } from "../ui";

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
  const [data, setData] = useState<Page<Doc>>();
  const [sel, setSel] = useState<Set<number>>(new Set());
  const [q, setQ] = useState(p.get("query") ?? "");
  const [busy, setBusy] = useState(false);
  const f = {
    query: p.get("query") ?? "",
    tag: p.get("tag") ?? "",
    correspondent: p.get("correspondent") ?? "",
    type: p.get("type") ?? "",
    storage: p.get("storage") ?? "",
    inbox: p.get("inbox") ?? "",
    ordering: p.get("ordering") ?? (p.get("query") ? "-score" : "-created"),
  };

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
    const desc = f.ordering.startsWith("-");
    try {
      await api("/api/saved_views/", {
        method: "POST",
        json: {
          name,
          sort_field: f.ordering.replace(/^-/, ""),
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
    navigate(`/documents?${qs({ ...f, ...patch, page: patch.page ?? "" })}`);
  const request = useRef(0);
  const load = () => {
    // only the newest request counts: a slow answer must not replace a later one
    const id = ++request.current;
    const newest = () => id === request.current;
    setBusy(true);
    api<Page<Doc>>(
      "/api/documents/?" +
        qs({
          query: f.query,
          tags__id__all: f.tag,
          correspondent__id: f.correspondent,
          document_type__id: f.type,
          storage_path__id: f.storage,
          is_in_inbox: f.inbox,
          ordering: f.ordering,
          page,
          page_size: SIZE,
          truncate_content: true,
        }),
    )
      .then((r) => {
        if (!newest()) return;
        setData(r);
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
        />
        <select aria-label="Tag" value={f.tag} onChange={(e) => set({ tag: (e.target as HTMLSelectElement).value })}>
          <option value="">Any tag</option>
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
            {storagePaths.value.map((t) => (
              <option value={t.id}>{t.name}</option>
            ))}
          </select>
        )}
        <select
          aria-label="Sort"
          value={f.ordering}
          onChange={(e) => set({ ordering: (e.target as HTMLSelectElement).value })}
        >
          {/* a saved view may sort by a field this list does not offer */}
          {!ORDER.some(([v]) => v === f.ordering) && <option value={f.ordering}>{f.ordering.replace(/^-/, "")}</option>}
          {ORDER.map(([v, l]) => (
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
        {can("add_savedview") && (
          <button type="button" onClick={saveView} title="Save the current filters as a view">
            Save view
          </button>
        )}
      </form>
      {sel.size > 0 && (
        <div class="bulk" role="toolbar" aria-label="Bulk actions">
          <b>{sel.size} selected</b>
          {can("change_document") && (
            <>
              <select
                aria-label="Add tag"
                onChange={(e) => {
                  const v = (e.target as HTMLSelectElement).value;
                  if (v) void bulk("add_tag", { tag: Number(v) });
                  (e.target as HTMLSelectElement).value = "";
                }}
              >
                <option value="">Add tag…</option>
                {tags.value.map((t) => (
                  <option value={t.id}>{t.name}</option>
                ))}
              </select>
              <select
                aria-label="Set correspondent"
                onChange={(e) => {
                  const v = (e.target as HTMLSelectElement).value;
                  if (v) void bulk("set_correspondent", { correspondent: Number(v) });
                  (e.target as HTMLSelectElement).value = "";
                }}
              >
                <option value="">Set correspondent…</option>
                {correspondents.value.map((t) => (
                  <option value={t.id}>{t.name}</option>
                ))}
              </select>
              <select
                aria-label="Set type"
                onChange={(e) => {
                  const v = (e.target as HTMLSelectElement).value;
                  if (v) void bulk("set_document_type", { document_type: Number(v) });
                  (e.target as HTMLSelectElement).value = "";
                }}
              >
                <option value="">Set type…</option>
                {docTypes.value.map((t) => (
                  <option value={t.id}>{t.name}</option>
                ))}
              </select>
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
                <th></th>
                <th>Title</th>
                <th>Correspondent</th>
                <th>Type</th>
                <th>Tags</th>
                <th>Created</th>
              </tr>
            </thead>
            <tbody>
              {data?.results.map((d) => (
                <tr key={d.id} class={sel.has(d.id) ? "sel" : ""}>
                  <td>
                    <input
                      type="checkbox"
                      aria-label={`Select ${d.title}`}
                      checked={sel.has(d.id)}
                      onChange={() => toggle(d.id)}
                    />
                  </td>
                  <td>
                    <Thumb id={d.id} title="" />
                  </td>
                  <td>
                    <Link href={`/documents/${d.id}`}>{d.title}</Link>
                    {d.__search_hit__ && (
                      <div class="hl" dangerouslySetInnerHTML={{ __html: sanitizeHl(d.__search_hit__.highlights) }} />
                    )}
                  </td>
                  <td>{nameOf(correspondents.value, d.correspondent)}</td>
                  <td>{nameOf(docTypes.value, d.document_type)}</td>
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
