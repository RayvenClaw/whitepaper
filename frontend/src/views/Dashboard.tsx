import { useEffect, useState } from "preact/hooks";
import { api, type Doc, type Page, qs, type SavedView } from "../api";
import { navigate } from "../router";
import { toApi, viewFilters, viewHref, viewOrder } from "../rules";
import { can, dashboardViews, me, queue, savedViews, tags } from "../session";
import { fmtDate, Link, Thumb } from "../ui";

interface Stats {
  documents_total: number;
  documents_inbox: number | null;
  character_count: number;
  tag_count: number;
  correspondent_count: number;
  document_type_count: number;
  document_file_type_counts: { mime_type: string; mime_type_count: number }[];
}

export default function Dashboard() {
  const [stats, setStats] = useState<Stats>();
  const [inbox, setInbox] = useState<Doc[]>([]);
  const [inboxIds, setInboxIds] = useState<number[]>([]);
  const [recent, setRecent] = useState<Doc[]>([]);
  useEffect(() => {
    api<Stats>("/api/statistics/")
      .then(setStats)
      .catch(() => {});
    if (can("view_document")) {
      api<Page<Doc>>("/api/documents/?is_in_inbox=true&ordering=-added&page_size=8&fields=id,title,added,created")
        .then((r) => {
          setInbox(r.results);
          setInboxIds(r.all?.length ? r.all : r.results.map((d) => d.id));
        })
        .catch(() => {});
      api<Page<Doc>>("/api/documents/?ordering=-added&page_size=8&fields=id,title,added,created")
        .then((r) => setRecent(r.results))
        .catch(() => {});
    }
  }, []);
  const openInbox = () => {
    queue.value = { ids: inboxIds, href: "/documents?inbox=true&ordering=-added" };
  };
  return (
    <>
      <h1>Dashboard</h1>
      {stats && (
        <div class="stats">
          <div>
            <b>{stats.documents_total}</b>
            <span>Documents</span>
          </div>
          {stats.documents_inbox !== null && (
            <div>
              <b>{stats.documents_inbox}</b>
              <span>In inbox</span>
            </div>
          )}
          <div>
            <b>{stats.tag_count}</b>
            <span>Tags</span>
          </div>
          <div>
            <b>{stats.correspondent_count}</b>
            <span>Correspondents</span>
          </div>
          <div>
            <b>{stats.document_type_count}</b>
            <span>Document types</span>
          </div>
          <div>
            <b>{stats.character_count.toLocaleString("en", { notation: "compact" })}</b>
            <span>Characters</span>
          </div>
        </div>
      )}
      {tags.value.some((t) => t.is_inbox_tag) && (
        <section>
          <div class="row heading">
            <h2>Inbox</h2>
            {inbox.length > 0 && (
              <button
                onClick={() => {
                  openInbox();
                  navigate(`/documents/${inboxIds[0]}`);
                }}
              >
                Go through inbox
              </button>
            )}
          </div>
          <ul class="cards">
            {inbox.length ? (
              inbox.map((d) => <Card key={d.id} d={d} onFollow={openInbox} />)
            ) : (
              <li class="muted">Nothing in the inbox.</li>
            )}
          </ul>
        </section>
      )}
      {savedViews.value
        .filter((v) => dashboardViews().includes(v.id))
        .map((v) => (
          <ViewSection key={v.id} v={v} />
        ))}
      <section>
        <h2>Recently added</h2>
        <ul class="cards">
          {recent.length ? (
            recent.map((d) => <Card key={d.id} d={d} onFollow={() => (queue.value = null)} />)
          ) : (
            <li class="muted">
              No documents yet.
              {can("add_document") && (
                <>
                  {" "}
                  <Link href="/upload">Upload one</Link>
                  {me.value?.user.is_superuser && (
                    <>
                      {" "}
                      or <Link href="/upload/import">import a paperless-ngx archive</Link>
                    </>
                  )}
                  .
                </>
              )}
            </li>
          )}
        </ul>
      </section>
    </>
  );
}

function Card({ d, onFollow }: { d: Doc; onFollow: () => void }) {
  return (
    <li>
      <Link href={`/documents/${d.id}`} onFollow={onFollow}>
        <Thumb id={d.id} title={d.title} />
        <span>
          {d.title}
          <small>{fmtDate(d.added)}</small>
        </span>
      </Link>
    </li>
  );
}

/** The first documents of a saved view (chosen under Manage → Saved views). */
function ViewSection({ v }: { v: SavedView }) {
  const [data, setData] = useState<Page<Doc>>();
  const href = viewHref(v);
  useEffect(() => {
    const query = { ...toApi(viewFilters(v)), ordering: viewOrder(v), page_size: 8, fields: "id,title,added,created" };
    api<Page<Doc>>(`/api/documents/?${qs(query)}`)
      .then(setData)
      .catch(() => {});
  }, [href]);
  return (
    <section>
      <div class="row heading">
        <h2>{v.name}</h2>
        {data && <Link href={href}>Show all {data.count}</Link>}
      </div>
      <ul class="cards">
        {data?.results.map((d) => (
          <Card
            key={d.id}
            d={d}
            onFollow={() => {
              queue.value = { ids: data.all?.length ? data.all : data.results.map((x) => x.id), href };
            }}
          />
        ))}
        {data && !data.results.length && <li class="muted">No documents.</li>}
      </ul>
    </section>
  );
}
