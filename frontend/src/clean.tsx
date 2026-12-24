// Cleaning up scanned pages: white paper, dark writing, no shadows and, if wanted, no creases. Only when somebody
// asks for it.
import { useEffect, useState } from "preact/hooks";
import { api, type Doc, fileChanged, type Page } from "./api";
import { loadCrops } from "./crops";
import { imageUrl, LOOKS, type Look, listed, lookName, type Quad } from "./quad";
import { errMsg, Modal, toast } from "./ui";

interface Looks {
  page_count: number;
  /** Pages that are pictures; the others are text and need none of this. */
  pictures: number[];
  /** Pages that are cleaned up. */
  pages: { page: number; look: Look; smooth: boolean }[];
}

/** Part of the file tools: choose how scanned pages look, or take it back. */
export function CleanTool({ id, off, onChanged }: { id: number; off: boolean; onChanged: () => void }) {
  const [looks, setLooks] = useState<Looks>();
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  // anew after each change of the file, which may turn or delete pages
  useEffect(() => {
    if (off) return;
    let on = true;
    api<Looks>(`/api/documents/${id}/looks/`)
      .then((l) => on && setLooks(l))
      .catch(() => {});
    return () => {
      on = false;
    };
  }, [id, off]);
  if (!looks?.pictures.length) return null;
  const save = async (look: Look, smooth = false, pages?: number[]) => {
    setBusy(true);
    try {
      const { task_id } = await api<{ task_id: string | null }>(`/api/documents/${id}/looks/`, {
        method: "POST",
        json: { look, smooth, pages },
      });
      setOpen(false);
      if (!task_id) return toast("It looks like that already");
      toast(look === "original" ? "The page as it was sent is coming back." : "Cleaning up. The text is read again.");
      onChanged();
    } catch (e) {
      toast(errMsg(e), true);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div class="row">
      <button disabled={off || busy} onClick={() => setOpen(true)}>
        Clean up scan…
      </button>
      {looks.pages.length > 0 && (
        <button disabled={off || busy} onClick={() => save("original")}>
          Undo clean-up
        </button>
      )}
      {open && <CleanDialog id={id} looks={looks} busy={busy} onClose={() => setOpen(false)} onSave={save} />}
    </div>
  );
}

function CleanDialog({
  id,
  looks,
  busy,
  onClose,
  onSave,
}: {
  id: number;
  looks: Looks;
  busy: boolean;
  onClose: () => void;
  onSave: (look: Look, smooth: boolean, pages?: number[]) => void;
}) {
  const { pictures } = looks;
  const [page, setPage] = useState(pictures[0] as number);
  const now = (p: number) => looks.pages.find((x) => x.page === p)?.look ?? "original";
  const smoothed = (p: number) => looks.pages.some((x) => x.page === p && x.smooth);
  const [look, setLook] = useState<Look>(() => (now(page) === "original" ? "bw" : now(page)));
  const [flat, setFlat] = useState(() => smoothed(page));
  // a page as it was sent keeps its creases, too
  const smooth = flat && look !== "original";
  // the pages are shown cut as they are stored
  const [cuts, setCuts] = useState<Record<number, Quad>>();
  useEffect(() => {
    loadCrops(id)
      .then((c) =>
        setCuts(Object.fromEntries(c.pages.filter((p) => p.state === "applied").map((p) => [p.page, p.corners]))),
      )
      .catch(() => setCuts({}));
  }, [id]);
  const url = (l: Look) => imageUrl(id, page, cuts?.[page], 1400, l, flat);
  const [ready, setReady] = useState<Record<string, boolean>>({});
  const [failed, setFailed] = useState(false);
  const many = pictures.length > 1;
  return (
    <Modal title="Clean up scan" onClose={onClose}>
      <p class="muted">
        Takes away shadows, folds and the tint of the paper and makes the writing dark and sharp. The original file is
        kept, so this can be undone at any time.
      </p>
      {many && (
        <label class="inline">
          Page
          <select value={page} onChange={(e) => setPage(Number(e.currentTarget.value))}>
            {pictures.map((p) => (
              <option key={p} value={p}>
                {p}
                {now(p) === "original" ? "" : ` (${lookName(now(p))}${smoothed(p) ? ", smoothed" : ""})`}
              </option>
            ))}
          </select>
        </label>
      )}
      <label class="inline">
        <input type="checkbox" checked={flat} onChange={(e) => setFlat(e.currentTarget.checked)} />
        Smooth out creases and folds
      </label>
      <p class="muted">For paper that was folded or crumpled: bent edges and lines become straight again.</p>
      {failed && <p class="err">This page cannot be shown.</p>}
      {cuts && (
        <div class="looks" hidden={failed}>
          <div class="choice" role="radiogroup" aria-label="How the page is to look">
            {LOOKS.map(([l, name]) => (
              <label key={l}>
                <input type="radio" name="look" checked={l === look} onChange={() => setLook(l)} />
                <span class="paper">
                  <img
                    src={url(l)}
                    alt=""
                    onLoad={() => setReady((r) => ({ ...r, [url(l)]: true }))}
                    onError={() => setFailed(true)}
                  />
                </span>
                {name}
              </label>
            ))}
          </div>
          <div class="paper large" aria-busy={!ready[url(look)]}>
            {ready[url(look)] ? (
              <img src={url(look)} alt={`Page ${page}, ${lookName(look)}`} />
            ) : (
              <p class="muted">Working on it…</p>
            )}
          </div>
        </div>
      )}
      <div class="row">
        <button class="primary" disabled={busy || failed} onClick={() => onSave(look, smooth)}>
          {many ? `Apply to all ${pictures.length} pages` : "Apply"}
        </button>
        {many && (
          <button disabled={busy || failed} onClick={() => onSave(look, smooth, [page])}>
            Only page {page}
          </button>
        )}
        <button onClick={onClose}>Cancel</button>
      </div>
      {many && pictures.length < looks.page_count && (
        <p class="muted">Pages that are text already stay as they are: this is about {pagesWord(pictures)}.</p>
      )}
    </Modal>
  );
}

const pagesWord = (l: number[]) => (l.length > 8 ? `${l.length} pages` : `pages ${listed(l)}`);

/** Clean up the scanned pages of several documents. `onNew` is called whenever some of them are done. */
export async function cleanAll(ids: number[], look: Look, smooth: boolean, onNew: () => void) {
  const times = async (of: number[]) =>
    new Map(
      (
        await api<Page<Doc>>(`/api/documents/?id__in=${of.join()}&fields=id,modified&page_size=${of.length}`)
      ).results.map((d) => [d.id, d.modified]),
    );
  const before = await times(ids);
  const { affected_documents } = await api<{ affected_documents: number[] }>("/api/documents/bulk_edit/", {
    method: "POST",
    json: { documents: ids, method: "clean_up", parameters: { look, smooth } },
  });
  const n = affected_documents.length;
  if (!n) return toast("They look like that already");
  toast(
    `${n} document${n === 1 ? " is" : "s are"} being changed.${n < ids.length ? " The others have no scanned pages or look like that already." : ""}`,
  );
  void follow(affected_documents, before, times, onNew);
}

async function follow(
  ids: number[],
  before: Map<number, string>,
  times: (of: number[]) => Promise<Map<number, string>>,
  onNew: () => void,
) {
  let left = ids;
  // one that cannot be read never changes, so there is an end to it
  for (let i = 0; i < 200 && left.length; i++) {
    await new Promise((r) => setTimeout(r, 3000));
    const now = await times(left).catch(() => null);
    if (!now) continue;
    const done = left.filter((id) => now.get(id) !== before.get(id));
    if (!done.length) continue;
    done.forEach(fileChanged);
    left = left.filter((id) => !done.includes(id));
    onNew();
  }
}
