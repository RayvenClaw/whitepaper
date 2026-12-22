import { useEffect, useState } from "preact/hooks";
import { api, type Page, type Task } from "../api";
import { attempt, errMsg, fmtDateTime, Link, toast } from "../ui";

const result = (t: Task) =>
  t.result_data?.error_message ??
  t.result_data?.reason ??
  (t.result_data?.document_id ? `Created document #${t.result_data.document_id}` : "");

export default function Tasks() {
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
  const dismiss = () =>
    attempt(async () => {
      await api("/api/tasks/acknowledge/", { method: "POST", json: { tasks: finished.map((t) => t.id) } });
      void load();
    });
  return (
    <>
      <h1>Tasks</h1>
      <div class="row">
        <button disabled={!finished.length} onClick={dismiss}>
          Dismiss finished
        </button>
      </div>
      <div class="table">
        <table>
          <thead>
            <tr>
              <th>Task</th>
              <th>Status</th>
              <th>Created</th>
              <th>Result</th>
            </tr>
          </thead>
          <tbody>
            {tasks.map((t) => (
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
            {!tasks.length && (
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
