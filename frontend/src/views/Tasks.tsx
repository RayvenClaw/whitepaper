import { useEffect, useRef, useState } from "preact/hooks";
import { ApiError, api, type Page, type Task } from "../api";
import { recount } from "../menu";
import { whileSeen } from "../repeat";
import { attempt, errMsg, fmtDateTime, Head, Link, Pager, Seg, toast } from "../ui";

const result = (t: Task) =>
  t.result_data?.error_message ??
  t.result_data?.reason ??
  (t.result_data?.document_id
    ? [`Created document #${t.result_data.document_id}`, ...(t.result_data.notes ?? [])].join(". ")
    : "");

type Show = "all" | "open" | "failed";
const TASKS = "/api/tasks/?acknowledged=false";
const SHOWS: Record<Show, string> = {
  all: "",
  open: "&is_complete=false",
  failed: "&status=failure&status=revoked",
};
interface Counts {
  all: number;
  needs_attention: number;
  in_progress: number;
}
const SIZE = 50;

export default function Tasks() {
  const [show, setShow] = useState<Show>("all");
  const [page, setPage] = useState(1);
  const [data, setData] = useState<Page<Task>>();
  const [counts, setCounts] = useState<Counts>();
  const rows = data?.results ?? [];
  const url = `${TASKS}${SHOWS[show]}&page=${page}&page_size=${SIZE}`;
  // an answer that comes after another page or kind was chosen is not wanted any more
  const wanted = useRef("");
  const load = async (quiet = false) => {
    try {
      const [d, c] = await Promise.all([
        api<Page<Task>>(url),
        api<Counts>("/api/tasks/status_counts/?acknowledged=false"),
      ]);
      if (wanted.current !== url) return;
      setData(d);
      setCounts(c);
    } catch (e) {
      if (wanted.current !== url) return;
      // the last ones of this page were dismissed meanwhile
      if (e instanceof ApiError && e.status === 404 && page > 1) setPage(1);
      else if (!quiet) toast(errMsg(e), true);
    }
  };
  useEffect(() => {
    wanted.current = url;
    void load();
    const stop = whileSeen(3000, () => load(true));
    return () => {
      stop();
      wanted.current = "";
    };
  }, [show, page]);
  const finished = counts ? counts.all - counts.in_progress : 0;
  const dismiss = () =>
    attempt(async () => {
      // all of them, not only those of this page
      const { all } = await api<Page<Task>>(`${TASKS}&is_complete=true&page_size=1`);
      await api("/api/tasks/acknowledge/", { method: "POST", json: { tasks: all } });
      recount();
      if (page > 1) setPage(1);
      else await load();
    });
  return (
    <>
      <Head title="Tasks">
        <Seg
          label="Show"
          value={show}
          options={(
            [
              ["all", "All"],
              ["open", "Running", counts?.in_progress],
              ["failed", "Failed", counts?.needs_attention],
            ] as const
          ).map(([k, l, n]) => [k, n === undefined ? l : `${l} (${n})`] as const)}
          onChange={(k) => {
            setShow(k);
            setPage(1);
          }}
        />
        <button disabled={!finished} onClick={dismiss}>
          Dismiss finished
        </button>
      </Head>
      <div class="table">
        <table class="stack">
          <thead>
            <tr>
              <th>Task</th>
              <th>Status</th>
              <th>Created</th>
              <th>Result</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((t) => (
              <tr key={t.id}>
                <td>{t.input_data?.filename ?? t.task_type_display}</td>
                <td>
                  <span class={`st ${t.status}`}>{t.status}</span>
                </td>
                <td class="nowrap">{fmtDateTime(t.date_created)}</td>
                <td>
                  {t.related_document_ids[0] ? (
                    <Link href={`/documents/${t.related_document_ids[0]}`}>{result(t)}</Link>
                  ) : (
                    result(t)
                  )}
                </td>
              </tr>
            ))}
            {data && !rows.length && (
              <tr>
                <td colspan={4} class="muted">
                  No tasks.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
      {data && data.count > SIZE && <Pager page={page} count={data.count} size={SIZE} onPage={setPage} />}
    </>
  );
}
