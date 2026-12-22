import { useEffect, useRef, useState } from "preact/hooks";
import { ApiError, api, apiFetch, type Page, type Task } from "../api";
import { errMsg, Link } from "../ui";

interface Item {
  id: number;
  name: string;
  status: "uploading" | "queued" | "success" | "failure" | "pending" | "started" | "revoked";
  taskId?: string;
  docId?: number | null;
  msg?: string;
}

let nextId = 0;

export default function Upload() {
  const [items, setItems] = useState<Item[]>([]);
  const [over, setOver] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const patch = (id: number, p: Partial<Item>) => setItems((cur) => cur.map((x) => (x.id === id ? { ...x, ...p } : x)));

  const send = async (files: File[]) => {
    const added = files.map((f) => ({ f, id: ++nextId }));
    setItems((c) => [...c, ...added.map(({ f, id }): Item => ({ id, name: f.name, status: "uploading" }))]);
    await Promise.all(
      added.map(async ({ f, id }) => {
        const fd = new FormData();
        fd.append("document", f);
        fd.append("from_webui", "true");
        try {
          const res = await apiFetch("/api/documents/post_document/", { method: "POST", body: fd });
          if (!res.ok) throw new ApiError(res.status, await res.json().catch(() => null));
          patch(id, { status: "queued", taskId: await res.json() });
        } catch (e) {
          patch(id, { status: "failure", msg: errMsg(e) });
        }
      }),
    );
  };

  useEffect(() => {
    const t = setInterval(async () => {
      const open = items.filter((it) => it.taskId && !["success", "failure", "revoked"].includes(it.status));
      for (const it of open) {
        try {
          const r = await api<Page<Task>>(`/api/tasks/?task_id=${it.taskId}`);
          const t = r.results[0];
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
    }, 1500);
    return () => clearInterval(t);
  }, [items]);

  const pick = (list: FileList | null) => {
    if (list?.length) void send([...list]);
  };
  return (
    <>
      <h1>Upload</h1>
      <div
        class={`drop${over ? " over" : ""}`}
        onDragOver={(e) => {
          e.preventDefault();
          setOver(true);
        }}
        onDragLeave={() => setOver(false)}
        onDrop={(e) => {
          e.preventDefault();
          setOver(false);
          pick(e.dataTransfer?.files ?? null);
        }}
      >
        <p>Drop files here, or</p>
        <button class="primary" onClick={() => input.current?.click()}>
          Choose files
        </button>
        <input
          ref={input}
          type="file"
          multiple
          hidden
          onChange={(e) => {
            const el = e.target as HTMLInputElement;
            pick(el.files);
            // so that choosing the same file again is a change
            el.value = "";
          }}
        />
      </div>
      <ul class="uploads">
        {items.map((it) => (
          <li key={it.id}>
            <span class={`st ${it.status}`}>{it.status}</span> <b>{it.name}</b>
            {it.status === "success" && it.docId && (
              <>
                {" "}
                — <Link href={`/documents/${it.docId}`}>open document</Link>
              </>
            )}
            {it.status === "failure" && <div class="err">{it.msg}</div>}
            {it.status === "revoked" && it.msg && <div class="muted">{it.msg}</div>}
          </li>
        ))}
      </ul>
    </>
  );
}
