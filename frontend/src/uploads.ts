// Uploads live outside the upload page, so they go on (and stay listed) while the user looks at something else.
import { signal } from "@preact/signals";
import { ApiError, api, apiFetch, type Page, type Task } from "./api";
import { recount } from "./menu";
import { type About, prefs } from "./prefs";
import { errMsg } from "./ui";

export interface Item {
  id: number;
  name: string;
  status: "waiting" | "uploading" | "queued" | Task["status"];
  taskId?: string;
  docId?: number | null;
  msg?: string;
  /** What did not work although the document is there. */
  notes?: string[];
}
export const uploads = signal<Item[]>([]);

let nextId = 0;
let timer: ReturnType<typeof setTimeout> | undefined;
const patch = (id: number, p: Partial<Item>) => {
  uploads.value = uploads.value.map((x) => (x.id === id ? { ...x, ...p } : x));
};
const open = () => uploads.value.filter((it) => it.taskId && !["success", "failure", "revoked"].includes(it.status));

function poll() {
  if (timer || !open().length) return;
  timer = setTimeout(async () => {
    // those sent first are done first; the others get their turn
    const some = open().slice(0, 50);
    const ids = some.map((it) => `task_id=${it.taskId}`).join("&");
    const tasks = await api<Page<Task>>(`/api/tasks/?page_size=${some.length}&${ids}`).catch(() => null);
    let done = false;
    for (const it of some) {
      const t = tasks?.results.find((x) => x.task_id === it.taskId);
      if (!t || t.status === it.status) continue;
      done ||= !["pending", "started"].includes(t.status);
      patch(it.id, {
        status: t.status,
        docId: t.related_document_ids[0] ?? t.result_data?.document_id ?? null,
        msg: t.result_data?.error_message ?? t.result_data?.reason,
        notes: t.result_data?.notes,
      });
    }
    if (done) recount();
    timer = undefined;
    poll();
  }, 1500);
}

/** How far all of them are. */
export const progress = () => {
  const all = uploads.value;
  const ended = all.filter((it) => ["success", "failure", "revoked"].includes(it.status)).length;
  return { all: all.length, ended, sending: all.some((it) => it.status === "waiting" || it.status === "uploading") };
};
// what was not sent yet is only in this window
addEventListener("beforeunload", (e) => {
  if (progress().sending) e.preventDefault();
});

/** Files sent at the same time. More would only share the same line, and a proxy may refuse so many. */
const LANES = 3;

/** Resolves once the files are sent: true if the server took all of them. */
export async function upload(files: File[], about: About = prefs().upload, title = ""): Promise<boolean> {
  const added = files.map((f) => ({ f, id: ++nextId }));
  uploads.value = [...uploads.value, ...added.map(({ f, id }): Item => ({ id, name: f.name, status: "waiting" }))];
  const send = async ({ f, id }: { f: File; id: number }) => {
    patch(id, { status: "uploading" });
    const fd = new FormData();
    fd.append("document", f);
    fd.append("from_webui", "true");
    if (title && files.length === 1) fd.append("title", title);
    for (const t of about.tags) fd.append("tags", String(t));
    if (about.correspondent) fd.append("correspondent", String(about.correspondent));
    if (about.document_type) fd.append("document_type", String(about.document_type));
    if (about.created) fd.append("created", about.created);
    try {
      const res = await apiFetch("/api/documents/post_document/", { method: "POST", body: fd });
      if (!res.ok) throw new ApiError(res.status, await res.json().catch(() => null));
      patch(id, { status: "queued", taskId: await res.json() });
      poll();
      return true;
    } catch (e) {
      patch(id, { status: "failure", msg: errMsg(e) });
      return false;
    }
  };
  let good = true;
  const rest = [...added];
  const lane = async () => {
    for (let next = rest.shift(); next; next = rest.shift()) good = (await send(next)) && good;
  };
  await Promise.all(Array.from({ length: LANES }, lane));
  return good;
}
