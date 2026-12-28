import { type ComponentChildren, Fragment } from "preact";
import { useEffect, useState } from "preact/hooks";
import { api, type Doc, type Page, qs, type SavedView } from "../api";
import { isoDay } from "../dates";
import { arrange, prefs, SECTIONS, type Section } from "../prefs";
import { navigate } from "../router";
import { toApi, viewFilters, viewHref, viewOrder } from "../rules";
import { can, dashboardViews, docTypes, me, queue, savedViews, tags } from "../session";
import { fmtDate, Head, Link, Thumb } from "../ui";

interface Stats {
  documents_total: number;
  documents_inbox: number | null;
  character_count: number;
  tag_count: number;
  correspondent_count: number;
  document_type_count: number;
  document_file_type_counts: { mime_type: string; mime_type_count: number }[];
}

/** The server's last backup. */
interface LastRun {
  status: string;
  error: string | null;
}

export default function Dashboard() {
  const p = prefs();
  const [stats, setStats] = useState<Stats>();
  // undefined until the server answered: only then it is known that there is nothing
  const [inbox, setInbox] = useState<Doc[]>();
  const [inboxIds, setInboxIds] = useState<number[]>([]);
  const [recent, setRecent] = useState<Doc[]>();
  const [backup, setBackup] = useState<LastRun | null>(null);
  useEffect(() => {
    if (me.value?.user.is_superuser)
      api<{ last_run: LastRun | null }>("/api/backup/")
        .then((r) => setBackup(r.last_run))
        .catch(() => {});
    api<Stats>("/api/statistics/")
      .then(setStats)
      .catch(() => {});
    if (can("view_document")) {
      const newest = { ordering: "-added", page_size: p.cards, fields: "id,title,added,created,modified" };
      api<Page<Doc>>(`/api/documents/?${qs({ is_in_inbox: true, ...newest })}`)
        .then((r) => {
          setInbox(r.results);
          setInboxIds(r.all?.length ? r.all : r.results.map((d) => d.id));
        })
        .catch(() => {});
      api<Page<Doc>>(`/api/documents/?${qs(newest)}`)
        .then((r) => setRecent(r.results))
        .catch(() => {});
    }
  }, []);
  const openInbox = () => {
    queue.value = { ids: inboxIds, href: "/documents?inbox=true&ordering=-added" };
  };
  const parts: Record<Section, () => ComponentChildren> = {
    stats: () => stats && <Numbers stats={stats} />,
    deadlines: () => p.deadlineField && can("view_document") && <Deadlines field={p.deadlineField} />,
    inbox: () =>
      tags.value.some((t) => t.is_inbox_tag) && (
        <Part
          title="Inbox"
          action={
            !!inbox?.length && (
              <button
                onClick={() => {
                  openInbox();
                  navigate(`/documents/${inboxIds[0]}`);
                }}
              >
                Go through inbox
              </button>
            )
          }
        >
          <ul class="cards">
            {inbox?.map((d) => (
              <Card key={d.id} d={d} onFollow={openInbox} />
            ))}
            {inbox && !inbox.length && <li class="muted">Nothing in the inbox.</li>}
          </ul>
        </Part>
      ),
    views: () =>
      dashboardViews().map((id) => {
        const v = savedViews.value.find((x) => x.id === id);
        return v && <ViewPart key={id} v={v} />;
      }),
    types: () => stats && <Kinds files={stats.document_file_type_counts} />,
    recent: () => (
      <Part title="Recently added">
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
      </Part>
    ),
  };
  const shown = arrange(
    SECTIONS.map(([k]) => k),
    p.sectionOrder,
  ).filter((k) => !p.hiddenSections.includes(k));
  return (
    <>
      <Head title="Dashboard">
        <Link href="/settings/dashboard" class="button">
          Customise
        </Link>
      </Head>
      {/* nobody looks at that page by chance */}
      {(backup?.status === "failed" || backup?.status === "partial") && (
        <p class="err" role="alert">
          The last backup {backup.status === "failed" ? "failed" : "is not complete"}
          {backup.error && `: ${backup.error}`} <Link href="/backup">Go to backups</Link>
        </p>
      )}
      {shown.map((k) => (
        <Fragment key={k}>{parts[k]()}</Fragment>
      ))}
      {!shown.length && <p class="muted">Every part of the dashboard is switched off.</p>}
    </>
  );
}

/** A part of the dashboard: its name, and at the other end what can be done with it. */
const Part = ({
  title,
  action,
  children,
}: {
  title: string;
  action?: ComponentChildren;
  children: ComponentChildren;
}) => (
  <section class="part">
    <header>
      <h2>{title}</h2>
      {action}
    </header>
    {children}
  </section>
);

function Numbers({ stats: s }: { stats: Stats }) {
  const all: [number | string | null, string, string?][] = [
    [s.documents_total, "Documents", "/documents"],
    [s.documents_inbox, "In inbox", "/documents?inbox=true"],
    [s.tag_count, "Tags", "/manage/tags"],
    [s.correspondent_count, "Correspondents", "/manage/correspondents"],
    [s.document_type_count, "Document types", "/manage/document_types"],
    [s.character_count.toLocaleString("en", { notation: "compact" }), "Characters"],
  ];
  return (
    <div class="stats">
      {all
        .filter(([n]) => n !== null)
        .map(([n, label, href]) => {
          const inside = (
            <>
              <b>{n?.toLocaleString()}</b>
              <span>{label}</span>
            </>
          );
          return href ? (
            <Link key={label} href={href}>
              {inside}
            </Link>
          ) : (
            <div key={label}>{inside}</div>
          );
        })}
    </div>
  );
}

/** What has to be done next, by the custom field chosen in the settings. */
function Deadlines({ field }: { field: number }) {
  const [list, setList] = useState<{ d: Doc; day: string }[]>();
  const today = isoDay();
  useEffect(() => {
    // those just missed are the most urgent
    const from = isoDay(new Date(Date.now() - prefs().deadlineDays * 86_400_000));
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
        setList(all.sort((a, b) => a.day.localeCompare(b.day)).slice(0, prefs().cards));
      })
      .catch(() => {});
  }, [field]);
  if (!list?.length) return null;
  return (
    <Part title="Deadlines">
      <ul class="lines card">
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
    </Part>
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
  const lists = (
    [
      ["Document types", types.map((t) => [t.name, t.document_count, `/documents?type=${t.id}`])],
      ["Files", files.map((f) => [fileKind(f.mime_type), f.mime_type_count])],
    ] as [string, [string, number, string?][]][]
  ).filter(([, rows]) => rows.length);
  if (!lists.length) return null;
  return (
    <div class="kinds">
      {lists.map(([title, rows]) => (
        <Part key={title} title={title}>
          <ul class="lines counts card">
            {rows.map(([name, n, href]) => (
              <li key={`${name} ${n}`}>
                <span>{href ? <Link href={href}>{name}</Link> : name}</span>
                <b>{n}</b>
              </li>
            ))}
          </ul>
        </Part>
      ))}
    </div>
  );
}

function Card({ d, onFollow }: { d: Doc; onFollow: () => void }) {
  return (
    <li>
      <Link href={`/documents/${d.id}`} onFollow={onFollow}>
        <Thumb d={d} title={d.title} />
        <span>
          {d.title}
          <small>{fmtDate(d.added)}</small>
        </span>
      </Link>
    </li>
  );
}

/** The first documents of a saved view (chosen in the settings of the dashboard). */
function ViewPart({ v }: { v: SavedView }) {
  const [data, setData] = useState<Page<Doc>>();
  const href = viewHref(v);
  useEffect(() => {
    const query = {
      ...toApi(viewFilters(v)),
      ordering: viewOrder(v),
      page_size: prefs().cards,
      fields: "id,title,added,created,modified",
    };
    api<Page<Doc>>(`/api/documents/?${qs(query)}`)
      .then(setData)
      .catch(() => {});
  }, [href]);
  return (
    <Part
      title={v.name}
      action={
        data && (
          <Link href={href} class="button">
            Show all {data.count}
          </Link>
        )
      }
    >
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
    </Part>
  );
}
