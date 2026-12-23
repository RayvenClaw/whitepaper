import { useEffect, useState } from "preact/hooks";
import { api } from "../api";
import { can, me } from "../session";
import { errMsg, fmtBytes, fmtDateTime, Head, Link } from "../ui";

interface Status {
  pngx_version: string;
  whitepaper_version: string;
  storage: { total: number; available: number };
  database: { status: string; error: string | null; url: string; migration_status: { latest_migration: string } };
  tasks: { classifier_last_trained: string | null };
}
interface Counts {
  in_progress: number;
  needs_attention: number;
  completed: number;
}

export default function System() {
  const [s, setS] = useState<Status>();
  const [tasks, setTasks] = useState<Counts>();
  const [failed, setFailed] = useState("");
  const load = () => {
    setFailed("");
    api<Status>("/api/status/")
      .then(setS)
      .catch((e) => setFailed(errMsg(e)));
    if (can("view_paperlesstask"))
      api<Counts>("/api/tasks/status_counts/?acknowledged=false")
        .then(setTasks)
        .catch(() => {});
  };
  useEffect(load, []);
  const used = s?.storage.total ? 1 - s.storage.available / s.storage.total : null;
  const low = used !== null && used > 0.9;
  return (
    <>
      <Head title="System">
        {me.value?.user.is_superuser && (
          <Link href="/settings/server" class="button">
            Server settings
          </Link>
        )}
        <button onClick={load}>Refresh</button>
      </Head>
      {failed && (
        <p class="err" role="alert">
          {failed}
        </p>
      )}
      {s && (
        <dl class="status card">
          <dt>Version</dt>
          <dd>
            {s.whitepaper_version} <span class="muted">(speaks the API of paperless-ngx {s.pngx_version})</span>
          </dd>
          <dt>Database</dt>
          <dd>
            <span class={`st ${s.database.status === "OK" ? "success" : "failure"}`}>{s.database.status}</span>{" "}
            {s.database.error ?? (
              <span class="muted">
                {s.database.url}, schema {s.database.migration_status.latest_migration}
              </span>
            )}
          </dd>
          <dt>Storage</dt>
          <dd>
            {used === null ? (
              "Unknown"
            ) : (
              <>
                {fmtBytes(s.storage.available)} free of {fmtBytes(s.storage.total)}{" "}
                {low && <span class="st failure">almost full</span>}
                <meter min={0} max={1} high={0.9} optimum={0} value={used} aria-label="Storage used">
                  {Math.round(used * 100)}%
                </meter>
              </>
            )}
          </dd>
          <dt>Automatic matching</dt>
          <dd>
            {s.tasks.classifier_last_trained
              ? `Learned from your documents on ${fmtDateTime(s.tasks.classifier_last_trained)}`
              : "Has not learned anything yet. It needs documents with tags, correspondents or types set to “Auto”."}
          </dd>
          {tasks && (
            <>
              <dt>Tasks</dt>
              <dd>
                {tasks.in_progress} running or waiting, {tasks.needs_attention} failed or refused.{" "}
                <Link href="/tasks">Show tasks</Link>
              </dd>
            </>
          )}
        </dl>
      )}
    </>
  );
}
