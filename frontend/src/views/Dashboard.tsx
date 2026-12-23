import { useEffect, useState } from "preact/hooks";
import { api, type Doc, type Page, qs, type SavedView } from "../api";
import { isoDay } from "../notes";
import { prefs, type Section } from "../prefs";
import { navigate } from "../router";
import { toApi, viewFilters, viewHref, viewOrder } from "../rules";
import { can, dashboardViews, docTypes, me, queue, savedViews, tags } from "../session";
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
  // undefined until the server answered: only then it is known that there is nothing
  const [inbox, setInbox] = useState<Doc[]>();
  const [inboxIds, setInboxIds] = useState<number[]>([]);
  const [recent, setRecent] = useState<Doc[]>();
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
  const shows = (s: Section) => !prefs().hiddenSections.includes(s);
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
      {shows("deadlines") && prefs().deadlineField && can("view_document") && (
        <Deadlines field={prefs().deadlineField as number} />
      )}
      {shows("inbox") && tags.value.some((t) => t.is_inbox_tag) && (
        <section>
          <div class="row heading">
            <h2>Inbox</h2>
            {!!inbox?.length && (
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
            {inbox?.map((d) => (
              <Card key={d.id} d={d} onFollow={openInbox} />
            ))}
            {inbox && !inbox.length && <li class="muted">Nothing in the inbox.</li>}
          </ul>
        </section>
      )}
      {savedViews.value
        .filter((v) => shows("views") && dashboardViews().includes(v.id))
        .map((v) => (
          <ViewSection key={v.id} v={v} />
        ))}
      {shows("types") && stats && <Kinds files={stats.document_file_type_counts} />}
      {shows("recent") && (
        <section>
          <h2>Recently added</h2>
          <ul class="cards">
            {recent?.map((d) => (
              <Card key={d.id} d={d} onFollow={() => (queue.value = null)} />
            ))}
            {recent && !recent.length && (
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
      )}
    </>
  );
}

/** What has to be done next, by the custom field chosen in the settings. */
function Deadlines({ field }: { field: number }) {
  const [list, setList] = useState<{ d: Doc; day: string }[]>();
  const today = isoDay();
  useEffect(() => {
    // those just missed are the most urgent
    const from = isoDay(new Date(Date.now() - 14 * 86_400_000));
    const query = {
      custom_field_query: JSON.stringify([field, "gte", from]),
      page_size: 100000,
      fields: "id,title,custom_fields",
    };
    api<Page<Doc>>(`/api/documents/?${qs(query)}`)
      .then((r) => {
        const all = r.results.map((d) => ({
          d,
          day: String(d.custom_fields.find((f) => f.field === field)?.value ?? ""),
        }));
        setList(all.sort((a, b) => a.day.localeCompare(b.day)).slice(0, 8));
      })
      .catch(() => {});
  }, [field]);
  if (!list?.length) return null;
  return (
    <section>
      <h2>Deadlines</h2>
      <ul class="lines">
        {list.map(({ d, day }) => (
          <li key={d.id}>
            <span class={day <= today ? "due now" : "due"}>
              {day === today ? "Today" : day < today ? `Was due ${fmtDate(day)}` : fmtDate(day)}
            </span>
            <Link href={`/documents/${d.id}`} onFollow={() => (queue.value = null)}>
              {d.title}
            </Link>
          </li>
        ))}
      </ul>
    </section>
  );
}

const fileKind = (mime: string) =>
  mime === "text/plain"
    ? "Text"
    : (mime.split("/").pop() ?? mime)
        .replace(/^(x-|vnd\.)/, "")
        .slice(0, 20)
        .toUpperCase();

function Kinds({ files }: { files: Stats["document_file_type_counts"] }) {
  const types = docTypes.value
    .filter((t) => t.document_count > 0)
    .sort((a, b) => b.document_count - a.document_count)
    .slice(0, 8);
  if (!types.length && !files.length) return null;
  return (
    <section class="kinds">
      {types.length > 0 && (
        <div>
          <h2>Document types</h2>
          <ul class="counts">
            {types.map((t) => (
              <li key={t.id}>
                <Link href={`/documents?type=${t.id}`}>{t.name}</Link>
                <b>{t.document_count}</b>
              </li>
            ))}
          </ul>
        </div>
      )}
      {files.length > 0 && (
        <div>
          <h2>Files</h2>
          <ul class="counts">
            {files.map((f) => (
              <li key={f.mime_type}>
                <span>{fileKind(f.mime_type)}</span>
                <b>{f.mime_type_count}</b>
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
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
