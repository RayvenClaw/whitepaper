// Several photographed pages become one PDF, which is uploaded like any other file.
import type { TargetedEvent } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { AboutFields } from "../about";
import { prefs } from "../prefs";
import { navigate, setGuard } from "../router";
import {
  type Corner,
  type Crop,
  moveCorner,
  NO_CROP,
  type Photo,
  photosToPdf,
  readPhoto,
  renderPhoto,
  scanFileName,
  turnCrop,
} from "../scan";
import { errMsg, Link, Modal, toast } from "../ui";
import { upload } from "../uploads";

interface PageItem extends Photo {
  id: number;
}
let nextId = 0;

const defaultTitle = () => {
  const d = new Date();
  const two = (n: number) => String(n).padStart(2, "0");
  return `Scan ${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${two(d.getHours())}.${two(d.getMinutes())}`;
};

export default function Scan() {
  const [pages, setPages] = useState<PageItem[]>([]);
  const [title, setTitle] = useState(defaultTitle);
  const [about, setAbout] = useState(prefs().upload);
  const [reading, setReading] = useState(0);
  const [saving, setSaving] = useState(false);
  const [cropping, setCropping] = useState<PageItem>();
  const camera = useRef<HTMLInputElement>(null);
  const files = useRef<HTMLInputElement>(null);
  /** The page the next photo takes the place of. */
  const replace = useRef<number | null>(null);
  const unsaved = useRef(false);
  unsaved.current = pages.length > 0 || reading > 0;

  useEffect(() => {
    setGuard(() => !unsaved.current || confirm("Leave without saving the scanned pages?"));
    const unload = (e: BeforeUnloadEvent) => {
      if (unsaved.current) e.preventDefault();
    };
    addEventListener("beforeunload", unload);
    return () => {
      setGuard(null);
      removeEventListener("beforeunload", unload);
    };
  }, []);

  const change = (id: number, p: Partial<Photo>) =>
    setPages((all) => all.map((x) => (x.id === id ? { ...x, ...p } : x)));
  const move = (i: number, by: number) =>
    setPages((all) => {
      const out = [...all];
      out.splice(i + by, 0, ...out.splice(i, 1));
      return out;
    });

  const add = async (list: File[], instead: number | null) => {
    setReading((n) => n + list.length);
    for (const f of list) {
      try {
        const photo = await readPhoto(f);
        if (instead !== null) change(instead, photo);
        else setPages((all) => [...all, { ...photo, id: ++nextId }]);
      } catch {
        toast(`${f.name} could not be read as an image`, true);
      }
      setReading((n) => n - 1);
    }
  };
  const picked = (e: TargetedEvent<HTMLInputElement>) => {
    const el = e.currentTarget;
    const list = [...(el.files ?? [])];
    // so that choosing the same file again is a change
    el.value = "";
    void add(list, replace.current);
    replace.current = null;
  };
  const take = (instead: number | null) => {
    replace.current = instead;
    camera.current?.click();
  };

  const save = async (e: Event) => {
    e.preventDefault();
    setSaving(true);
    try {
      const pdf = await photosToPdf(pages);
      // the pages stay here if the server did not get them
      if (!(await upload([new File([pdf], scanFileName(title), { type: "application/pdf" })], about, title.trim()))) {
        toast("The scan was not uploaded. Your pages are still here; try again.", true);
        return;
      }
      setGuard(null);
      unsaved.current = false;
      navigate("/upload");
    } catch (err) {
      toast(errMsg(err), true);
    } finally {
      setSaving(false);
    }
  };

  const busy = saving || reading > 0;
  return (
    <>
      <h1>Scan pages</h1>
      <p class="muted">Take one photo per page. They are saved together as one searchable PDF.</p>
      <div class="row">
        <button class={pages.length ? "" : "primary"} disabled={saving} onClick={() => take(null)}>
          {pages.length ? "Photograph next page" : "Take photo"}
        </button>
        <button
          disabled={saving}
          onClick={() => {
            replace.current = null;
            files.current?.click();
          }}
        >
          Add pictures
        </button>
        {!pages.length && <Link href="/upload">Back to upload</Link>}
      </div>
      <input ref={camera} type="file" accept="image/*" capture="environment" hidden onChange={picked} />
      <input ref={files} type="file" accept="image/*" multiple hidden onChange={picked} />
      <ol class="scans" aria-label="Pages">
        {pages.map((p, i) => (
          <li key={p.id}>
            <Preview photo={p} label={`Page ${i + 1}`} />
            <b>Page {i + 1}</b>
            <fieldset disabled={saving} aria-label={`Page ${i + 1}`}>
              <button disabled={i === 0} aria-label="Move forward" title="Move forward" onClick={() => move(i, -1)}>
                ←
              </button>
              <button
                disabled={i === pages.length - 1}
                aria-label="Move back"
                title="Move back"
                onClick={() => move(i, 1)}
              >
                →
              </button>
              <button
                aria-label="Turn right"
                title="Turn right"
                onClick={() => change(p.id, { turns: (p.turns + 1) % 4, crop: turnCrop(p.crop) })}
              >
                ↻
              </button>
              <button onClick={() => setCropping(p)}>Crop</button>
              <button onClick={() => take(p.id)}>Retake</button>
              <button class="danger" onClick={() => setPages((all) => all.filter((x) => x.id !== p.id))}>
                Remove
              </button>
            </fieldset>
          </li>
        ))}
      </ol>
      {reading > 0 && (
        <p class="muted" role="status">
          Reading {reading === 1 ? "a picture" : `${reading} pictures`}…
        </p>
      )}
      {pages.length > 0 && (
        <form class="narrow" onSubmit={save}>
          <label>
            Title
            <input
              value={title}
              maxLength={120}
              required
              disabled={saving}
              onInput={(e) => setTitle(e.currentTarget.value)}
            />
          </label>
          <AboutFields about={about} onChange={setAbout} />
          <button class="primary" disabled={busy}>
            {saving ? "Saving…" : `Save ${pages.length === 1 ? "1 page" : `${pages.length} pages`} as PDF`}
          </button>
        </form>
      )}
      {cropping && (
        <CropDialog
          photo={cropping}
          onClose={() => setCropping(undefined)}
          onCrop={(crop) => {
            change(cropping.id, { crop });
            setCropping(undefined);
          }}
        />
      )}
    </>
  );
}

/** The object URL of a page drawn as it will be saved. */
function useRendered({ jpeg, turns, crop }: Photo, maxSide: number) {
  const [src, setSrc] = useState<string>();
  useEffect(() => {
    let on = true;
    let url: string | undefined;
    renderPhoto({ jpeg, turns, crop }, maxSide)
      .then((b) => {
        if (!on) return;
        url = URL.createObjectURL(b);
        setSrc(url);
      })
      .catch((e) => on && toast(errMsg(e), true));
    return () => {
      on = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [jpeg, turns, crop, maxSide]);
  return src;
}

function Preview({ photo, label }: { photo: Photo; label: string }) {
  const src = useRendered(photo, 600);
  return <div class="sheet">{src && <img src={src} alt={label} />}</div>;
}

const CORNERS: [Corner, string][] = [
  ["tl", "Top left corner"],
  ["tr", "Top right corner"],
  ["bl", "Bottom left corner"],
  ["br", "Bottom right corner"],
];
const KEYS: Record<string, [number, number]> = {
  ArrowLeft: [-0.01, 0],
  ArrowRight: [0.01, 0],
  ArrowUp: [0, -0.01],
  ArrowDown: [0, 0.01],
};

function CropDialog({ photo, onClose, onCrop }: { photo: Photo; onClose: () => void; onCrop: (c: Crop) => void }) {
  const [crop, setCrop] = useState(photo.crop);
  const src = useRendered({ ...photo, crop: NO_CROP }, 1400);
  const area = useRef<HTMLDivElement>(null);
  const pct = (n: number) => `${n * 100}%`;
  const at = (c: Corner) => ({ x: c[1] === "l" ? crop.l : 1 - crop.r, y: c[0] === "t" ? crop.t : 1 - crop.b });
  return (
    <Modal title="Crop page" onClose={onClose}>
      <p class="muted">Drag the corners, or select one and use the arrow keys.</p>
      <div class="crop">
        <div ref={area}>
          {src && <img src={src} alt="Whole page" draggable={false} />}
          <div class="mask">
            <div
              class="keep"
              style={{ left: pct(crop.l), top: pct(crop.t), right: pct(crop.r), bottom: pct(crop.b) }}
            />
          </div>
          {CORNERS.map(([c, label]) => (
            <button
              key={c}
              type="button"
              aria-label={label}
              style={{ left: pct(at(c).x), top: pct(at(c).y) }}
              onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
              onPointerMove={(e) => {
                if (!e.currentTarget.hasPointerCapture(e.pointerId) || !area.current) return;
                const box = area.current.getBoundingClientRect();
                const x = (e.clientX - box.left) / box.width;
                const y = (e.clientY - box.top) / box.height;
                setCrop((now) => moveCorner(now, c, x, y));
              }}
              onKeyDown={(e) => {
                const by = KEYS[e.key];
                if (!by) return;
                e.preventDefault();
                setCrop(moveCorner(crop, c, at(c).x + by[0], at(c).y + by[1]));
              }}
            />
          ))}
        </div>
      </div>
      <div class="row">
        <button class="primary" onClick={() => onCrop(crop)}>
          Crop
        </button>
        <button onClick={() => setCrop(NO_CROP)}>Whole page</button>
        <button onClick={onClose}>Cancel</button>
      </div>
    </Modal>
  );
}
