// Pages that were not cut to the paper: what the server proposes, and setting the corners by hand.
import { signal } from "@preact/signals";
import { useEffect, useRef, useState } from "preact/hooks";
import { api, fileChanged, type Page, type Task } from "./api";
import { imageUrl, listed, movePoint, type PageCrop, type Quad, usable, WHOLE } from "./quad";
import { errMsg, Modal, toast } from "./ui";

export interface Crops {
  page_count: number;
  pages: PageCrop[];
}
export const loadCrops = (id: number) => api<Crops>(`/api/documents/${id}/crops/`);

/** Documents that were cut on the upload page and are still being made anew, with the number of tasks. */
export const recutting = signal<Record<number, number>>({});
const count = (id: number, by: number) => {
  recutting.value = { ...recutting.value, [id]: (recutting.value[id] ?? 0) + by };
};

/** Waits for the server, also after the upload page was left: until then the old file is the current one. */
async function awaitCut(id: number, task: string) {
  count(id, 1);
  for (let i = 0; i < 400; i++) {
    await new Promise((r) => setTimeout(r, 1500));
    const t = await api<Page<Task>>(`/api/tasks/?task_id=${task}`).catch(() => null);
    const status = t?.results[0]?.status;
    if (status && status !== "pending" && status !== "started") break;
  }
  fileChanged(id);
  count(id, -1);
}

/** `null` leaves the page whole. `false` if the server did not take it, else the task that makes the file anew. */
export async function saveCrops(id: number, pages: { page: number; corners: Quad | null }[]) {
  try {
    return await api<{ task_id: string | null }>(`/api/documents/${id}/crops/`, { method: "POST", json: { pages } });
  } catch (e) {
    toast(errMsg(e), true);
    return false;
  }
}

/** The page as it was sent, with the outline of what is kept. */
function Before({ id, page, corners }: { id: number; page: number; corners: Quad }) {
  return (
    <span class="outlined">
      <img src={imageUrl(id, page, undefined, 700)} alt={`Page ${page} as uploaded`} />
      <svg viewBox="0 0 1 1" preserveAspectRatio="none" aria-hidden="true">
        <polygon points={corners.map((p) => p.join(",")).join(" ")} />
      </svg>
    </span>
  );
}

/** Asks about pages that do not seem to fit. Nothing is shown if all do. Without `onChanged`, the document is
 * listed in `recutting` until its new file is there. */
export function CropProposals({ id, onChanged }: { id: number; onChanged?: () => void }) {
  const [pages, setPages] = useState<PageCrop[]>([]);
  const [busy, setBusy] = useState(false);
  const [adjust, setAdjust] = useState<PageCrop>();
  useEffect(() => {
    let on = true;
    loadCrops(id)
      .then((c) => on && setPages(c.pages.filter((p) => p.state === "suggested")))
      .catch(() => {});
    return () => {
      on = false;
    };
  }, [id]);
  if (!pages.length) return null;
  const decide = async (list: PageCrop[], cut: boolean) => {
    setBusy(true);
    const ok = await saveCrops(
      id,
      list.map((p) => ({ page: p.page, corners: cut ? p.corners : null })),
    );
    setBusy(false);
    if (!ok) return;
    setAdjust(undefined);
    setPages((all) => all.filter((p) => !list.some((x) => x.page === p.page)));
    if (cut) {
      toast("Cut to fit. The text is read again.");
      if (onChanged) onChanged();
      else if (ok.task_id) void awaitCut(id, ok.task_id);
    }
  };
  const [first] = pages as [PageCrop];
  const many = pages.length > 1;
  return (
    <section class="proposal" aria-label="Proposed cut">
      <p>
        <b>
          {many ? `Pages ${listed(pages.map((p) => p.page))} do` : `Page ${first.page} does`} not seem to fit the paper.
        </b>{" "}
        Cut and straighten {many ? "them" : "it"} like this? The original file is kept.
      </p>
      <div class="pair">
        <figure>
          <Before id={id} page={first.page} corners={first.corners} />
          <figcaption>{many ? `Page ${first.page} now` : "Now"}</figcaption>
        </figure>
        <figure>
          <img src={imageUrl(id, first.page, first.corners, 700)} alt={`Page ${first.page} after cutting`} />
          <figcaption>Proposed</figcaption>
        </figure>
      </div>
      <div class="row">
        <button class="primary" disabled={busy} onClick={() => decide([first], true)}>
          {many ? `Cut page ${first.page}` : "Cut to fit"}
        </button>
        {many && (
          <button disabled={busy} onClick={() => decide(pages, true)}>
            Cut all {pages.length} pages
          </button>
        )}
        <button disabled={busy} onClick={() => setAdjust(first)}>
          Adjust…
        </button>
        <button disabled={busy} onClick={() => decide([first], false)}>
          Leave as it is
        </button>
      </div>
      {adjust && (
        <CropEditor
          id={id}
          page={adjust.page}
          corners={adjust.corners}
          busy={busy}
          onClose={() => setAdjust(undefined)}
          onSave={(corners) => decide([{ ...adjust, corners }], true)}
        />
      )}
    </section>
  );
}

const NAMES = ["Top left corner", "Top right corner", "Bottom right corner", "Bottom left corner"];
const KEYS: Record<string, [number, number]> = {
  ArrowLeft: [-0.005, 0],
  ArrowRight: [0.005, 0],
  ArrowUp: [0, -0.005],
  ArrowDown: [0, 0.005],
};

/** Each corner is set by itself, so that a page photographed at an angle becomes a rectangle. */
export function CropEditor({
  id,
  page,
  corners,
  busy,
  onClose,
  onSave,
}: {
  id: number;
  page: number;
  corners: Quad;
  busy: boolean;
  onClose: () => void;
  onSave: (q: Quad) => void;
}) {
  const [quad, setQuad] = useState(corners);
  const [ready, setReady] = useState(false);
  const [failed, setFailed] = useState(false);
  const area = useRef<HTMLDivElement>(null);
  const ok = usable(quad);
  const around = quad.map((p) => p.join(" ")).join("L");
  return (
    <Modal title={`Cut page ${page}`} onClose={onClose}>
      <p class="muted">Drag the corners to those of the paper, or select one and use the arrow keys.</p>
      {failed && <p class="err">This page is not a picture and cannot be cut.</p>}
      <div class="crop quad">
        <div ref={area} hidden={failed}>
          <img
            src={imageUrl(id, page)}
            alt="Whole page"
            draggable={false}
            onLoad={() => setReady(true)}
            onError={() => setFailed(true)}
          />
          {ready && (
            <>
              <svg viewBox="0 0 1 1" preserveAspectRatio="none" aria-hidden="true">
                <path class="off" fill-rule="evenodd" d={`M0 0H1V1H0ZM${around}Z`} />
                <path class={ok ? "line" : "line bad"} d={`M${around}Z`} />
              </svg>
              {quad.map(([x, y], i) => (
                <button
                  key={NAMES[i]}
                  type="button"
                  aria-label={NAMES[i]}
                  style={{ left: `${x * 100}%`, top: `${y * 100}%` }}
                  onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
                  onPointerMove={(e) => {
                    if (!e.currentTarget.hasPointerCapture(e.pointerId) || !area.current) return;
                    const box = area.current.getBoundingClientRect();
                    const to = [(e.clientX - box.left) / box.width, (e.clientY - box.top) / box.height] as const;
                    setQuad((q) => movePoint(q, i, ...to));
                  }}
                  onKeyDown={(e) => {
                    const by = KEYS[e.key];
                    if (!by) return;
                    e.preventDefault();
                    setQuad((q) => movePoint(q, i, x + by[0], y + by[1]));
                  }}
                />
              ))}
            </>
          )}
        </div>
      </div>
      <div class="row">
        <button class="primary" disabled={busy || !ready || !ok} onClick={() => onSave(quad)}>
          Cut
        </button>
        <button disabled={!ready} onClick={() => setQuad(WHOLE)}>
          Whole page
        </button>
        <button onClick={onClose}>Cancel</button>
      </div>
    </Modal>
  );
}

/** Part of the file tools: cut any page by hand, change a cut, or undo it. */
export function CropTool({
  id,
  pages,
  off,
  onChanged,
}: {
  id: number;
  pages: number;
  off: boolean;
  onChanged: () => void;
}) {
  const [page, setPage] = useState(1);
  const [crops, setCrops] = useState<PageCrop[]>([]);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  // anew after each change of the file, which may turn or delete pages
  useEffect(() => {
    if (off) return;
    let on = true;
    loadCrops(id)
      .then((c) => on && setCrops(c.pages))
      .catch(() => {});
    return () => {
      on = false;
    };
  }, [id, off]);
  const at = Math.min(page, pages);
  const now = crops.find((c) => c.page === at);
  const cut = now?.state === "applied";
  const save = async (corners: Quad | null) => {
    setBusy(true);
    const ok = await saveCrops(id, [{ page: at, corners }]);
    setBusy(false);
    if (!ok) return;
    setOpen(false);
    toast(corners ? "Cut to fit. The text is read again." : "The whole page is back. The text is read again.");
    onChanged();
  };
  return (
    <div class="row">
      {pages > 1 && (
        <label>
          Page to cut
          <input
            type="number"
            min={1}
            max={pages}
            value={at}
            onChange={(e) => setPage(Math.min(Math.max(Math.trunc(Number(e.currentTarget.value)) || 1, 1), pages))}
          />
        </label>
      )}
      <button disabled={off || busy} onClick={() => setOpen(true)}>
        {cut ? "Change cut…" : "Cut page…"}
      </button>
      {cut && (
        <button disabled={off || busy} onClick={() => save(null)}>
          Undo cut
        </button>
      )}
      {open && (
        <CropEditor
          id={id}
          page={at}
          corners={now?.corners ?? WHOLE}
          busy={busy}
          onClose={() => setOpen(false)}
          onSave={(q) => save(String(q) === String(WHOLE) ? null : q)}
        />
      )}
    </div>
  );
}
