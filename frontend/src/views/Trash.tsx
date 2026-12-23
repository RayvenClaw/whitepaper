import { useEffect, useState } from "preact/hooks";
import { api, type Doc, type Page } from "../api";
import { can, me } from "../session";
import { errMsg, fmtDate, Head, toast } from "../ui";

type Trashed = Doc & { deleted_at: string };

export default function Trash() {
  const [list, setDocs] = useState<Trashed[]>();
  const docs = list ?? [];
  const [sel, setSel] = useState<Set<number>>(new Set());
  const load = () =>
    api<Page<Trashed>>("/api/trash/?page_size=200")
      .then((r) => {
        setDocs(r.results);
        setSel(new Set());
      })
      .catch((e) => toast(errMsg(e), true));
  useEffect(() => {
    void load();
  }, []);
  const act = async (action: "restore" | "empty", ids = [...sel]) => {
    if (
      action === "empty" &&
      !confirm(
        ids.length ? `Permanently delete ${ids.length} document(s)?` : "Permanently delete everything in the trash?",
      )
    )
      return;
    try {
      await api("/api/trash/", { method: "POST", json: { documents: ids, action } });
      toast(action === "restore" ? "Restored" : "Deleted");
      void load();
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const toggle = (id: number) => {
    const n = new Set(sel);
    n.has(id) ? n.delete(id) : n.add(id);
    setSel(n);
  };
  const days = me.value?.settings.trash_delay as number | undefined;
  return (
    <>
      <Head title="Trash">
        <button disabled={!sel.size} onClick={() => act("restore")}>
          Restore selected
        </button>
        {can("delete_document") && (
          <button class="danger" disabled={!docs.length} onClick={() => act("empty", [...sel])}>
            {sel.size ? "Delete selected" : "Empty trash"}
          </button>
        )}
      </Head>
      <p class="muted">
        Deleted documents can be restored for {days === 1 ? "one day" : days ? `${days} days` : "a while"}, then they
        are gone for good.
      </p>
      <div class="table">
        <table>
          <thead>
            <tr>
              <th class="check">
                <input
                  type="checkbox"
                  aria-label="Select all"
                  checked={docs.length > 0 && sel.size === docs.length}
                  onChange={(e) =>
                    setSel((e.target as HTMLInputElement).checked ? new Set(docs.map((d) => d.id)) : new Set())
                  }
                />
              </th>
              <th>Title</th>
              <th>Deleted</th>
            </tr>
          </thead>
          <tbody>
            {docs.map((d) => (
              <tr key={d.id} class={sel.has(d.id) ? "sel" : ""}>
                <td>
                  <input
                    type="checkbox"
                    aria-label={`Select ${d.title}`}
                    checked={sel.has(d.id)}
                    onChange={() => toggle(d.id)}
                  />
                </td>
                <td>{d.title}</td>
                <td class="nowrap">{fmtDate(d.deleted_at)}</td>
              </tr>
            ))}
            {list && !docs.length && (
              <tr>
                <td colspan={3} class="muted">
                  The trash is empty.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
    </>
  );
}
