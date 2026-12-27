import { useEffect, useState } from "preact/hooks";
import { ApiError, api, type Doc, type Page } from "../api";
import { can, me } from "../session";
import { errMsg, fmtDate, Head, Pager, Tick, toast, useTicked } from "../ui";

type Trashed = Doc & { deleted_at: string };

const SIZE = 100;

export default function Trash() {
  const [page, setPage] = useState(1);
  const [data, setData] = useState<Page<Trashed>>();
  const docs = data?.results ?? [];
  const count = data?.count ?? 0;
  const [sel, setSel, toggle] = useTicked(docs.map((d) => d.id));
  const load = async () => {
    try {
      setData(await api<Page<Trashed>>(`/api/trash/?page=${page}&page_size=${SIZE}`));
      setSel(new Set());
    } catch (e) {
      // nothing is left on this page
      if (e instanceof ApiError && e.status === 404 && page > 1) setPage(1);
      else toast(errMsg(e), true);
    }
  };
  useEffect(() => {
    void load();
  }, [page]);
  /** Without any that are ticked it is about all of them. */
  const act = async (action: "restore" | "empty", ids = [...sel]) => {
    if (action === "restore" && !ids.length) return;
    if (
      action === "empty" &&
      !confirm(
        ids.length
          ? `Permanently delete ${ids.length} document(s)?`
          : `Permanently delete everything in the trash (${count} document(s))?`,
      )
    )
      return;
    try {
      await api("/api/trash/", { method: "POST", json: ids.length ? { documents: ids, action } : { action } });
      toast(action === "restore" ? "Restored" : "Deleted");
      void load();
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
  const days = me.value?.settings.trash_delay as number | undefined;
  return (
    <>
      <Head title="Trash">
        <button disabled={!sel.size} onClick={() => act("restore")}>
          Restore selected
        </button>
        {can("delete_document") && (
          <button class="danger" disabled={!count} onClick={() => act("empty", [...sel])}>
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
                  <Tick id={d.id} name={d.title} on={sel.has(d.id)} onToggle={toggle} />
                </td>
                <td>{d.title}</td>
                <td class="nowrap">{fmtDate(d.deleted_at)}</td>
              </tr>
            ))}
            {data && !docs.length && (
              <tr>
                <td colspan={3} class="muted">
                  The trash is empty.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
      {count > SIZE && <Pager page={page} count={count} size={SIZE} onPage={setPage} />}
    </>
  );
}
