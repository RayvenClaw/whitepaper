import { useEffect, useRef, useState } from "preact/hooks";
import { api, apiFetch, type Page, type Task } from "../api";
import { Link, toast } from "../ui";

interface Item {
  name: string;
  status: "uploading" | "queued" | "success" | "failure" | "pending" | "started" | "revoked";
  taskId?: string;
  docId?: number | null;
  msg?: string;
}

export default function Upload() {
  const [items, setItems] = useState<Item[]>([]);
  const [over, setOver] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const patch = (i: number, p: Partial<Item>) => setItems((cur) => cur.map((x, j) => (j === i ? { ...x, ...p } : x)));

  const send = async (files: File[]) => {
    const start = items.length;
    setItems((c) => [...c, ...files.map((f): Item => ({ name: f.name, status: "uploading" }))]);
    await Promise.all(
      files.map(async (f, k) => {
        const fd = new FormData();
        fd.append("document", f);
        fd.append("from_webui", "true");
        try {
          const res = await apiFetch("/api/documents/post_document/", { method: "POST", body: fd });
          if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);
          patch(start + k, { status: "queued", taskId: await res.json() });
        } catch (e) {
          patch(start + k, { status: "failure", msg: String(e instanceof Error ? e.message : e) });
        }
      }),
    );
  };

  useEffect(() => {
    const t = setInterval(async () => {
      const open = items
        .map((it, i) => ({ it, i }))
        .filter(({ it }) => it.taskId && !["success", "failure", "revoked"].includes(it.status));
      for (const { it, i } of open) {
        try {
          const r = await api<Page<Task>>(`/api/tasks/?task_id=${it.taskId}`);
          const t = r.results[0];
          if (t)
            patch(i, {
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
    else toast("No files selected", true);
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
        <input ref={input} type="file" multiple hidden onChange={(e) => pick((e.target as HTMLInputElement).files)} />
      </div>
      <ul class="uploads">
        {items.map((it) => (
          <li key={it.taskId ?? it.name + it.status}>
            <span class={`st ${it.status}`}>{it.status}</span> <b>{it.name}</b>
            {it.status === "success" && it.docId && (
              <>
                {" "}
                — <Link href={`/documents/${it.docId}`}>open document</Link>
              </>
            )}
            {it.status === "failure" && <div class="err">{it.msg}</div>}
          </li>
        ))}
      </ul>
    </>
  );
}
