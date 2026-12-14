import { useEffect, useState } from "preact/hooks";
import { api, type Task } from "../api";
import { Link, errMsg, fmtDate, toast } from "../ui";

export default function Tasks() {
  const [tasks, setTasks] = useState<Task[]>([]);
  const load = () => api<Task[]>("/api/tasks/").then(setTasks).catch((e) => toast(errMsg(e), true));
  useEffect(() => { void load(); const t = setInterval(load, 3000); return () => clearInterval(t); }, []);
  const ack = async (ids: number[]) => { await api("/api/tasks/acknowledge/", { method: "POST", json: { tasks: ids } }); void load(); };
  const open = tasks.filter((t) => !t.acknowledged);
  return (
    <>
      <h1>Tasks</h1>
      <div class="row"><button disabled={!open.some((t) => t.status === "SUCCESS" || t.status === "FAILURE")} onClick={() => ack(open.filter((t) => ["SUCCESS", "FAILURE"].includes(t.status)).map((t) => t.id))}>Dismiss finished</button></div>
      <table><thead><tr><th>File</th><th>Status</th><th>Started</th><th>Result</th></tr></thead>
        <tbody>{open.map((t) => <tr key={t.id}><td>{t.task_file_name}</td><td><span class={"st " + t.status}>{t.status}</span></td><td>{fmtDate(t.date_created)}</td>
          <td>{t.related_document ? <Link href={`/documents/${t.related_document}`}>{t.result}</Link> : t.result}</td></tr>)}
          {!open.length && <tr><td colspan={4} class="muted">No tasks.</td></tr>}</tbody></table>
    </>
  );
}
