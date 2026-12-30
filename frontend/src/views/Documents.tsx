import type { ComponentChildren } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { ApiError, api, type Doc, download, type Entity, type Page, qs } from "../api";
import { CfInput, showCf } from "../cf";
import { cleanAll } from "../clean";
import { tagColors } from "../colors";
import { ActiveFilters, addId, MoreFilters } from "../filters";
import { Icon } from "../icons";
import { useKeys } from "../keys";
import { recount } from "../menu";
import { COLUMNS, type Column, columnsOf, prefs, setPrefs, sorted } from "../prefs";
import { LOOKS, type Look } from "../quad";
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
import { trashed } from "../trash";
import {
  attempt,
  errMsg,
  fmtDate,
  Head,
  Link,
  Modal,
  Pager,
  Seg,
  SortHead,
  Thumb,
  Tick,
  toast,
  useTicked,
} from "../ui";

const ORDER: [string, string][] = [
  ["-created", "Created (newest)"],
  ["created", "Created (oldest)"],
  ["-added", "Added (newest)"],
  ["added", "Added (oldest)"],
  ["-modified", "Changed (newest)"],
  ["title", "Title (A to Z)"],
  ["-title", "Title (Z to A)"],
  ["correspondent__name", "Correspondent"],
  ["document_type__name", "Type"],
  ["-score", "Relevance"],
];
/** An order that is chosen by clicking a column, or comes from a saved view of another app. */
const orderName = (o: string) => {
  const key = o.replace(/^-/, "");
  const name = COLUMNS.find(([, , by]) => by === key)?.[1] ?? key;
  return `${name} (${o.startsWith("-") ? "descending" : "ascending"})`;
};
const headOf = (c: Column) =>
  c.startsWith("cf:") ? customFields.value.find((f) => `cf:${f.id}` === c)?.name : COLUMNS.find(([k]) => k === c)?.[1];

const count = (n: number) => (n === 1 ? "1 document" : `${n.toLocaleString()} documents`);

const Tags = ({ ids }: { ids: number[] }) => (
  <>
    {ids.map((id) => {
      const t = tags.value.find((x) => x.id === id);
      return (
        <span key={id} class="tag" style={tagColors(t)}>
          {t?.name ?? `#${id}`}
        </span>
      );
    })}
  </>
);

const SHORT = ["date", "monetary", "integer", "float", "boolean"];
/** The class of a column's cells: `c-title`, `c-cf3`. Dates and numbers do not break. */
const classOf = (c: Column) => {
  const type = customFields.value.find((f) => `cf:${f.id}` === c)?.data_type;
  return `c-${c.replace(":", "")}${type && SHORT.includes(type) ? " nowrap" : ""}`;
};

/** What stands in a column; null leaves the cell empty. */
function cell(d: Doc, c: Column): ComponentChildren {
  switch (c) {
    case "preview":
      return (
        // the title beside it leads there too, and one stop for the keyboard is enough
        <Link href={`/documents/${d.id}`} class="sheet" tabIndex={-1} title={d.title}>
          <Thumb d={d} />
        </Link>
      );
    case "title":
      return (
        <>
          <Link href={`/documents/${d.id}`}>{d.title}</Link>
          {d.__search_hit__ && (
            <div class="hl" dangerouslySetInnerHTML={{ __html: sanitizeHl(d.__search_hit__.highlights) }} />
          )}
        </>
      );
    case "correspondent":
      return nameOf(correspondents.value, d.correspondent) || null;
    case "type":
      return nameOf(docTypes.value, d.document_type) || null;
    case "storage":
      return nameOf(storagePaths.value, d.storage_path) || null;
    case "tags":
      return d.tags.length ? <Tags ids={d.tags} /> : null;
    case "asn":
      return d.archive_serial_number;
    case "pages":
      return d.page_count;
    case "created":
      return fmtDate(d.created_date);
    case "added":
      return fmtDate(d.added);
    case "modified":
      return fmtDate(d.modified);
    default: {
      const field = d.custom_fields.find((f) => `cf:${f.field}` === c);
      return field
        ? showCf(
            customFields.value.find((f) => f.id === field.field),
            field.value,
          ) || null
        : null;
    }
  }
}

export default function Documents({ path }: { path: string }) {
  const p = params(path);
  const page = Number(p.get("page") ?? 1);
  const { pageSize, listView, thumbs } = prefs();
  // a custom field may be gone since its column was chosen
  const columns = columnsOf(prefs()).filter((c) => headOf(c) !== undefined);
  const [data, setData] = useState<Page<Doc>>();
  const [sel, setSel, toggle] = useTicked(data?.results.map((d) => d.id) ?? []);
  const [q, setQ] = useState(p.get("query") ?? "");
  const [busy, setBusy] = useState(false);
  const [dialog, setDialog] = useState<"view" | "permissions" | "field" | "merge" | null>(null);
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
  /** The view that was opened last. It stays that one while its filters are changed. */
  const opened = useRef<number>(undefined);
  const here = viewHref({
    filter_rules: toRules(f),
    sort_field: ordering.replace(/^-/, ""),
    sort_reverse: ordering.startsWith("-"),
  });
  const view = savedViews.value.find((v) => viewHref(v) === here);
  if (view) opened.current = view.id;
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
          page_size: pageSize,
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
  useEffect(load, [path, pageSize]);

  const shown = data?.results.map((d) => d.id) ?? [];
  const whole = shown.length > 0 && shown.every((id) => sel.has(id));
  /** All the filter finds; very long results come without their ids. */
  const every = data?.all ?? [];
  const pages = data ? Math.ceil(data.count / pageSize) : 1;
  const turn = (by: number) => page + by >= 1 && page + by <= pages && set({ page: String(page + by) });
  useKeys({
    a: () => setSel(whole ? new Set() : new Set(shown)),
    n: () => turn(1),
    p: () => turn(-1),
  });

  const bulk = async (method: string, parameters: Record<string, unknown> = {}) => {
    const documents = [...sel];
    try {
      const { affected_documents } = await api<{ affected_documents: number[] }>("/api/documents/bulk_edit/", {
        method: "POST",
        json: { documents, method, parameters },
      });
      if (method === "fill_in") {
        const n = affected_documents.length;
        toast(n ? `${count(n)} got something new` : "Nothing found that is missing");
      } else if (method === "delete") trashed(count(documents.length), documents, load);
      else toast(`${count(documents.length)} changed`);
      recount();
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
        body: JSON.stringify({ documents: [...sel], content: "archive" }),
      }),
    );

  return (
    <>
      <Head title={f.inbox === "true" ? "Inbox" : "Documents"}>
        <Link href="/settings/list" class="button">
          Customise
        </Link>
      </Head>
      <form
        class={`filters${more ? " open" : ""}`}
        onSubmit={(e) => {
          e.preventDefault();
          set({ query: q, page: "" });
        }}
        role="search"
      >
        <div class="search">
          <input
            type="search"
            placeholder="Search text, title:tax, “exact words”, inv*"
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
          <button class="primary">Search</button>
          <button type="button" aria-expanded={more} onClick={() => setMore(!more)}>
            <Icon name="filter" /> More filters
          </button>
          {can("add_savedview") && (
            <button type="button" onClick={() => setDialog("view")} title="Save the current filters as a view">
              <Icon name="view" /> Save view
            </button>
          )}
        </div>
        <div class="pickers">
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
            {sorted(tags.value).map((t) => (
              <option key={t.id} value={t.id}>
                {t.name}
              </option>
            ))}
          </select>
          <One
            label="Correspondent"
            any="Any correspondent"
            none="Without correspondent"
            list={correspondents.value}
            value={f.correspondent}
            on={(correspondent) => set({ correspondent })}
          />
          <One
            label="Document type"
            any="Any type"
            none="Without type"
            list={docTypes.value}
            value={f.type}
            on={(type) => set({ type })}
          />
          {(storagePaths.value.length > 0 || f.storage) && (
            <One
              label="Storage path"
              any="Any storage path"
              none="Without storage path"
              list={storagePaths.value}
              value={f.storage}
              on={(storage) => set({ storage })}
            />
          )}
        </div>
      </form>
      {more && <MoreFilters key={f.cf} f={f} set={set} />}
      <ActiveFilters f={f} more={similar} set={set} />
      {sel.size > 0 && (
        <div class="bulk" role="toolbar" aria-label="Bulk actions">
          <b>
            {sel.size.toLocaleString()} selected{" "}
            {whole && every.length > sel.size && (
              <button class="quiet more-of" onClick={() => setSel(new Set(every))}>
                Select all {every.length.toLocaleString()}
              </button>
            )}
            <button class="quiet" onClick={() => setSel(new Set())}>
              Clear
            </button>
          </b>
          {can("change_document") && (
            <>
              <button
                title="Correspondent, type, storage path and tags, where nothing was chosen yet. Corrects a date that is a birthday"
                onClick={() => bulk("fill_in")}
              >
                Fill in what is missing
              </button>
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
              {/* their order is chosen from what is on this page */}
              {sel.size > 1 && [...sel].every((id) => shown.includes(id)) && can("add_document") && (
                <button onClick={() => setDialog("merge")}>Merge…</button>
              )}
              <select
                aria-label="Clean up scans"
                title="White paper and dark writing, without shadows. The original files are kept."
                onChange={(e) => {
                  const [look, smooth] = e.currentTarget.value.split("+") as [Look | "", string?];
                  e.currentTarget.value = "";
                  if (look) void attempt(() => cleanAll([...sel], look, smooth !== undefined, load));
                }}
              >
                <option value="">Clean up scans…</option>
                {LOOKS.map(([k, name]) => (
                  <option key={k} value={k}>
                    {name}
                  </option>
                ))}
                <optgroup label="Also smooth out creases and folds">
                  {LOOKS.filter(([k]) => k !== "original").map(([k, name]) => (
                    <option key={k} value={`${k}+smooth`}>
                      {name}, smoothed
                    </option>
                  ))}
                </optgroup>
              </select>
              <button onClick={() => setDialog("permissions")}>Permissions…</button>
              <button
                onClick={() =>
                  confirm(`Read the text of ${count(sel.size)} again? The text stored now is replaced.`) &&
                  bulk("reprocess")
                }
              >
                Read text again
              </button>
            </>
          )}
          <button onClick={zip}>Download ZIP</button>
          {can("delete_document") && (
            <button
              class="danger"
              onClick={() =>
                (!prefs().askTrash || confirm(`Move ${count(sel.size)} to the trash?`)) && void bulk("delete")
              }
            >
              Delete
            </button>
          )}
        </div>
      )}
      {dialog === "view" && (
        <SaveView filters={f} ordering={ordering} last={opened.current} onClose={() => setDialog(null)} />
      )}
      {dialog === "permissions" && <Permissions ids={[...sel]} onClose={() => setDialog(null)} onSaved={load} />}
      {dialog === "field" && (
        <FieldDialog
          n={sel.size}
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
      <div class="listhead">
        <label class="inline">
          <input
            type="checkbox"
            aria-label="Select all"
            disabled={!data?.results.length}
            checked={whole}
            onChange={(e) => setSel((e.target as HTMLInputElement).checked ? new Set(shown) : new Set())}
          />
          Select all
        </label>
        <span class="muted" role="status">
          {data && count(data.count)}
        </span>
        <select
          aria-label="Sort"
          value={ordering}
          onChange={(e) => set({ ordering: (e.target as HTMLSelectElement).value })}
        >
          {!ORDER.some(([v]) => v === ordering) && <option value={ordering}>{orderName(ordering)}</option>}
          {ORDER.filter(([v]) => ranked || v !== "-score").map(([v, l]) => (
            <option key={v} value={v}>
              {l}
            </option>
          ))}
        </select>
        <Seg
          label="Show as"
          value={listView}
          options={[
            ["table", <Icon key="i" name="list" />, "Table"],
            ["cards", <Icon key="i" name="grid" />, "Cards"],
          ]}
          onChange={(v) => void attempt(() => setPrefs({ listView: v }))}
        />
      </div>
      <div class={`thumbs-${thumbs}${busy ? " busy" : ""}`}>
        {data && !data.results.length ? (
          <p class="empty muted">No documents match.</p>
        ) : listView === "cards" ? (
          <ul class="tiles">
            {data?.results.map((d) => (
              <li key={d.id} class={sel.has(d.id) ? "sel" : ""}>
                <Tick id={d.id} name={d.title} on={sel.has(d.id)} onToggle={toggle} />
                {columns.includes("preview") && cell(d, "preview")}
                {columns
                  .filter((c) => c !== "preview")
                  .map((c) => {
                    const inside = cell(d, c);
                    return (
                      inside != null && (
                        <div key={c} class={classOf(c)} title={c === "title" ? undefined : headOf(c)}>
                          {/* a bare number or yes says nothing without its name */}
                          {(c.startsWith("cf:") || ["asn", "pages", "added", "modified"].includes(c)) && (
                            <span class="muted">{headOf(c)}: </span>
                          )}
                          {inside}
                        </div>
                      )
                    );
                  })}
              </li>
            ))}
          </ul>
        ) : (
          <div class="table">
            <table class="docs">
              <thead>
                <tr>
                  <th class="check">
                    <span class="sr">Selected</span>
                  </th>
                  {columns.map((c) => (
                    <HeadCell key={c} c={c} ordering={ordering} onSort={(o) => set({ ordering: o })} />
                  ))}
                </tr>
              </thead>
              <tbody>
                {data?.results.map((d) => (
                  <tr key={d.id} class={sel.has(d.id) ? "sel" : ""}>
                    <td class="check">
                      <Tick id={d.id} name={d.title} on={sel.has(d.id)} onToggle={toggle} />
                    </td>
                    {columns.map((c) => (
                      <td key={c} class={classOf(c)} data-label={headOf(c)}>
                        {cell(d, c)}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
      {data && data.count > 0 && (
        <Pager
          page={page}
          count={data.count}
          size={pageSize}
          onPage={(n) => set({ page: String(n) })}
          onSize={(n) => {
            // the page of the same number would show other documents
            if (page > 1) set({ page: "" });
            void attempt(() => setPrefs({ pageSize: n }));
          }}
        />
      )}
    </>
  );
}

/** The heading of a column. Where the server can sort by it, a click does, and a second one turns the order round. */
function HeadCell({ c, ordering, onSort }: { c: Column; ordering: string; onSort: (o: string) => void }) {
  const by = COLUMNS.find(([k]) => k === c)?.[2];
  const name = c === "preview" ? <span class="sr">Preview</span> : headOf(c);
  if (!by) return <th class={classOf(c)}>{name}</th>;
  // the newest and the highest number first, names from A
  const first = ["created", "added", "modified", "page_count", "archive_serial_number"].includes(by) ? `-${by}` : by;
  return (
    <SortHead by={by} first={first} order={ordering} onOrder={onSort} class={classOf(c)}>
      {name}
    </SortHead>
  );
}

/** One of a list, any, or none. */
const One = ({
  label,
  any,
  none,
  list,
  value,
  on,
}: {
  label: string;
  any: string;
  none: string;
  list: Entity[];
  value: string;
  on: (v: string) => void;
}) => (
  <select aria-label={label} value={value} onChange={(e) => on(e.currentTarget.value)}>
    <option value="">{any}</option>
    <option value="none">{none}</option>
    {sorted(list).map((t) => (
      <option key={t.id} value={t.id}>
        {t.name}
      </option>
    ))}
  </select>
);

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
  n,
  onClose,
  onApply,
}: {
  n: number;
  onClose: () => void;
  onApply: (parameters: Record<string, unknown>) => void;
}) {
  const [field, setField] = useState(customFields.value[0].id);
  const [value, setValue] = useState<unknown>(null);
  const def = customFields.value.find((f) => f.id === field);
  const v = def?.data_type === "boolean" ? !!value : value;
  return (
    <Modal title={`Custom field on ${count(n)}`} onClose={onClose}>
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
              confirm(`Remove “${def?.name}” and its value from ${count(n)}?`) &&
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

/** Keeps the filters the list has now, as a view of their own or in the place of what another one had. */
function SaveView({
  filters,
  ordering,
  last,
  onClose,
}: {
  filters: Filters;
  ordering: string;
  last?: number;
  onClose: () => void;
}) {
  const mine = can("change_savedview") ? savedViews.value.filter((v) => v.user_can_change) : [];
  const [into, setInto] = useState(mine.find((v) => v.id === last)?.id);
  const [name, setName] = useState(mine.find((v) => v.id === last)?.name ?? "");
  const [busy, setBusy] = useState(false);
  const save = async (e: Event) => {
    e.preventDefault();
    setBusy(true);
    await attempt(async () => {
      const what = {
        name: name.trim(),
        sort_field: ordering.replace(/^-/, ""),
        sort_reverse: ordering.startsWith("-"),
        filter_rules: toRules(filters),
      };
      if (into) await api(`/api/saved_views/${into}/`, { method: "PATCH", json: what });
      else
        await api("/api/saved_views/", {
          method: "POST",
          json: { ...what, show_in_sidebar: true, show_on_dashboard: false },
        });
      await loadViews();
      toast(into ? "View changed" : "View saved");
      onClose();
    });
    setBusy(false);
  };
  return (
    <Modal title="Save view" onClose={onClose}>
      <form onSubmit={save}>
        <p class="muted">A view keeps the filters and the order the list has now.</p>
        {mine.length > 0 && (
          <label>
            Save as
            <select
              value={into ?? ""}
              onChange={(e) => {
                const v = mine.find((x) => x.id === Number(e.currentTarget.value));
                setInto(v?.id);
                setName(v?.name ?? "");
              }}
            >
              <option value="">A new view</option>
              {mine.map((v) => (
                <option key={v.id} value={v.id}>
                  Change “{v.name}”
                </option>
              ))}
            </select>
          </label>
        )}
        <label>
          Name
          <input
            value={name}
            required
            pattern=".*\S.*"
            maxLength={128}
            onInput={(e) => setName(e.currentTarget.value)}
          />
        </label>
        <div class="row">
          <button class="primary" disabled={busy}>
            {into ? "Change view" : "Save view"}
          </button>
          <button type="button" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </Modal>
  );
}
