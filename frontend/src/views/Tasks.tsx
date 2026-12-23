import { useEffect, useState } from "preact/hooks";
import { api, type Page, type Task } from "../api";
import { recount } from "../menu";
import { attempt, errMsg, fmtDateTime, Head, Link, Seg, toast } from "../ui";

const result = (t: Task) =>
  t.result_data?.error_message ??
  t.result_data?.reason ??
  (t.result_data?.document_id ? `Created document #${t.result_data.document_id}` : "");

type Show = "all" | "open" | "failed";
const SHOWS: Record<Show, (t: Task) => boolean> = {
  all: () => true,
  open: (t) => t.status === "pending" || t.status === "started",
  failed: (t) => t.status === "failure" || t.status === "revoked",
};

export default function Tasks() {
  const [show, setShow] = useState<Show>("all");
  const [tasks, setTasks] = useState<Task[]>([]);
  const load = (quiet = false) =>
    api<Page<Task>>("/api/tasks/?acknowledged=false&page_size=100")
      .then((r) => setTasks(r.results))
      .catch((e) => quiet || toast(errMsg(e), true));
  useEffect(() => {
    void load();
    const t = setInterval(() => load(true), 3000);
    return () => clearInterval(t);
  }, []);
  const finished = tasks.filter((t) => ["success", "failure", "revoked"].includes(t.status));
  const rows = tasks.filter(SHOWS[show]);
  const dismiss = () =>
    attempt(async () => {
      await api("/api/tasks/acknowledge/", { method: "POST", json: { tasks: finished.map((t) => t.id) } });
      recount();
      void load();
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
              ["open", "Running"],
              ["failed", "Failed"],
            ] as const
          ).map(([k, l]) => [k, k === "all" ? l : `${l} (${tasks.filter(SHOWS[k]).length})`] as const)}
          onChange={setShow}
        />
        <button disabled={!finished.length} onClick={dismiss}>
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
            {!rows.length && (
              <tr>
                <td colspan={4} class="muted">
                  No tasks.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
    </>
  );
}
