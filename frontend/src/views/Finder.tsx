// Finds a document, a label, a view or a page from anywhere: a few letters, the arrow keys, Enter.
import { useEffect, useRef, useState } from "preact/hooks";
import { api, type Doc, type Entity, fileUrl, type Page, qs } from "../api";
import { best, type Hit, unfinished } from "../find";
import { Icon, type IconName } from "../icons";
import { groups, orderedViews, SETTINGS } from "../menu";
import { navigate } from "../router";
import { viewHref } from "../rules";
import { can, correspondents, docTypes, nameOf, queue, tags } from "../session";
import { errMsg, fmtDate, Modal } from "../ui";

const labels = (list: Entity[], q: string, kind: string, icon: IconName, param: string): Hit[] =>
  best(list, q, 4).map((e) => ({
    key: `${param}${e.id}`,
    label: e.name,
    note: `${kind}, ${e.document_count} ${e.document_count === 1 ? "document" : "documents"}`,
    icon,
    href: `/documents?${param}=${e.id}`,
  }));

function known(q: string): Hit[] {
  const pages = [...groups().flatMap((g) => g.entries), SETTINGS].map((e) => ({ ...e, name: e.label }));
  return [
    ...best(pages, q, 3).map((e): Hit => ({ key: e.key, label: e.label, note: "Page", icon: e.icon, href: e.href })),
    ...best(orderedViews(), q, 3).map(
      (v): Hit => ({ key: `view:${v.id}`, label: v.name, note: "Saved view", icon: "view", href: viewHref(v) }),
    ),
    ...labels(correspondents.value, q, "Correspondent", "person", "correspondent"),
    ...labels(tags.value, q, "Tag", "label", "tag"),
    ...labels(docTypes.value, q, "Document type", "doc", "type"),
  ];
}

export default function Finder({ onClose }: { onClose: () => void }) {
  const [q, setQ] = useState("");
  const [docs, setDocs] = useState<Doc[]>([]);
  const [state, setState] = useState<"" | "busy" | string>("");
  const [at, setAt] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const query = q.trim();
  useEffect(() => {
    if (query.length < 2 || !can("view_document")) {
      setDocs([]);
      return setState("");
    }
    let on = true;
    setState("busy");
    const t = setTimeout(() => {
      const fields = "id,title,created,created_date,correspondent,modified";
      api<Page<Doc>>(`/api/documents/?${qs({ query: unfinished(query), page_size: 8, fields })}`)
        .then((r) => {
          if (!on) return;
          setDocs(r.results);
          setState("");
        })
        .catch((e) => on && setState(errMsg(e)));
    }, 150);
    return () => {
      on = false;
      clearTimeout(t);
    };
  }, [query]);

  const hits: Hit[] = !query
    ? []
    : [
        ...known(query),
        ...docs.map(
          (d): Hit => ({
            key: `/documents/${d.id}`,
            label: d.title,
            note: [nameOf(correspondents.value, d.correspondent), fmtDate(d.created_date)].filter(Boolean).join(" · "),
            icon: "doc",
            href: `/documents/${d.id}`,
            doc: d,
          }),
        ),
        ...(can("view_document")
          ? [
              {
                key: "all",
                label: `Search all documents for “${query}”`,
                note: "",
                icon: "filter",
                href: `/documents?${qs({ query })}`,
              } satisfies Hit,
            ]
          : []),
      ];
  const chosen = Math.min(at, Math.max(0, hits.length - 1));
  useEffect(() => {
    list.current?.children[chosen]?.scrollIntoView({ block: "nearest" });
  }, [chosen, hits.length]);
  const open = (h: Hit | undefined) => {
    if (!h) return;
    // the finder closes first: a page with unsaved input may ask before it is left
    onClose();
    if (h.doc) queue.value = { ids: docs.map((d) => d.id), href: `/documents?${qs({ query })}` };
    navigate(h.href);
  };
  return (
    <Modal title="Find" class="finder" onClose={onClose}>
      <input
        type="text"
        role="combobox"
        aria-label="Find a document, label or page"
        aria-expanded={hits.length > 0}
        aria-controls="found"
        aria-activedescendant={hits.length ? `found-${chosen}` : undefined}
        aria-autocomplete="list"
        autocomplete="off"
        spellcheck={false}
        placeholder="Find a document, label or page"
        value={q}
        onInput={(e) => {
          setQ(e.currentTarget.value);
          setAt(0);
        }}
        onKeyDown={(e) => {
          const by = { ArrowDown: 1, ArrowUp: -1 }[e.key];
          if (by && hits.length) setAt((chosen + by + hits.length) % hits.length);
          else if (e.key === "Enter") open(hits[chosen]);
          else return;
          e.preventDefault();
        }}
      />
      <div id="found" role="listbox" aria-label="Found" ref={list}>
        {hits.map((h, i) => (
          <div
            key={h.key}
            id={`found-${i}`}
            role="option"
            tabIndex={-1}
            aria-selected={i === chosen}
            onMouseMove={() => i !== chosen && setAt(i)}
            onClick={() => open(h)}
          >
            {h.doc ? (
              <img
                class="thumb"
                src={fileUrl(h.doc, "thumb")}
                alt=""
                onError={(e) => (e.currentTarget.style.visibility = "hidden")}
              />
            ) : (
              <Icon name={h.icon} />
            )}
            <span>
              {h.label}
              {h.note && <small>{h.note}</small>}
            </span>
          </div>
        ))}
      </div>
      <p class="muted" role="status">
        {state === "busy"
          ? "Searching…"
          : state ||
            (query
              ? `${docs.length ? "" : "No document found. "}`
              : "Type a few letters. Arrow keys choose, Enter opens.")}
      </p>
    </Modal>
  );
}
