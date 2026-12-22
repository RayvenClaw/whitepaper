import { useEffect, useState } from "preact/hooks";
import { api, type Doc, type Page } from "../api";
import { can, tags } from "../session";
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
  const [recent, setRecent] = useState<Doc[]>([]);
  useEffect(() => {
    api<Stats>("/api/statistics/")
      .then(setStats)
      .catch(() => {});
    if (can("view_document")) {
      api<Page<Doc>>("/api/documents/?is_in_inbox=true&ordering=-added&page_size=8&fields=id,title,added,created")
        .then((r) => setInbox(r.results))
        .catch(() => {});
      api<Page<Doc>>("/api/documents/?ordering=-added&page_size=8&fields=id,title,added,created")
        .then((r) => setRecent(r.results))
        .catch(() => {});
    }
  }, []);
  const row = (d: Doc) => (
    <li key={d.id}>
      <Link href={`/documents/${d.id}`}>
        <Thumb id={d.id} title={d.title} />
        <span>
          {d.title}
          <small>{fmtDate(d.added)}</small>
        </span>
      </Link>
    </li>
  );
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
          <h2>Inbox</h2>
          <ul class="cards">{inbox.length ? inbox.map(row) : <li class="muted">Nothing in the inbox.</li>}</ul>
        </section>
      )}
      <section>
        <h2>Recently added</h2>
        <ul class="cards">
          {recent.length ? (
            recent.map(row)
          ) : (
            <li class="muted">
              No documents yet.
              {can("add_document") && (
                <>
                  {" "}
                  <Link href="/upload">Upload one</Link>.
                </>
              )}
            </li>
          )}
        </ul>
      </section>
    </>
  );
}
