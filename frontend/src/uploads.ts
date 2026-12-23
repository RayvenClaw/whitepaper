// Uploads live outside the upload page, so they go on (and stay listed) while the user looks at something else.
import { signal } from "@preact/signals";
import { ApiError, api, apiFetch, type Page, type Task } from "./api";
import { recount } from "./menu";
import { type About, prefs } from "./prefs";
import { errMsg } from "./ui";

export interface Item {
  id: number;
  name: string;
  status: "uploading" | "queued" | Task["status"];
  taskId?: string;
  docId?: number | null;
  msg?: string;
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
    for (const it of open()) {
      try {
        const t = (await api<Page<Task>>(`/api/tasks/?task_id=${it.taskId}`)).results[0];
        if (t && !["pending", "started"].includes(t.status)) recount();
        if (t)
          patch(it.id, {
            status: t.status,
            docId: t.related_document_ids[0] ?? t.result_data?.document_id ?? null,
            msg: t.result_data?.error_message ?? t.result_data?.reason,
          });
      } catch {
        /* keep polling */
      }
    }
    timer = undefined;
    poll();
  }, 1500);
}

/** Resolves once the files are sent: true if the server took all of them. */
export async function upload(files: File[], about: About = prefs().upload, title = ""): Promise<boolean> {
  const added = files.map((f) => ({ f, id: ++nextId }));
  uploads.value = [...uploads.value, ...added.map(({ f, id }): Item => ({ id, name: f.name, status: "uploading" }))];
  const sent = await Promise.all(
    added.map(async ({ f, id }) => {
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
    }),
  );
  return sent.every(Boolean);
}
