// Photographed pages: turning, cropping, and putting them into one PDF. Everything happens in the browser.

/** What is cut off each side, as a fraction of the page the way round it is shown. */
export interface Crop {
  l: number;
  t: number;
  r: number;
  b: number;
}
export interface Photo {
  jpeg: Blob;
  /** Clockwise quarter turns. */
  turns: number;
  crop: Crop;
}
export type Corner = "tl" | "tr" | "bl" | "br";

export const NO_CROP: Crop = { l: 0, t: 0, r: 0, b: 0 };
/** At least this much of each side stays. */
const MIN_LEFT = 0.1;
/** Longest side of a stored photo: about 250 dpi on A4, enough for OCR and within what phones can draw. */
const MAX_SIDE = 3000;

/** The same cut after a clockwise quarter turn of the page: what was at the bottom is now on the left. */
export const turnCrop = (c: Crop): Crop => ({ l: c.b, t: c.l, r: c.t, b: c.r });

/** Move one corner of the kept area to `x`, `y` (fractions of the page). */
export function moveCorner(c: Crop, corner: Corner, x: number, y: number): Crop {
  const clamp = (v: number, max: number) => Math.min(Math.max(v, 0), max);
  const out = { ...c };
  if (corner[1] === "l") out.l = clamp(x, 1 - c.r - MIN_LEFT);
  else out.r = clamp(1 - x, 1 - c.l - MIN_LEFT);
  if (corner[0] === "t") out.t = clamp(y, 1 - c.b - MIN_LEFT);
  else out.b = clamp(1 - y, 1 - c.t - MIN_LEFT);
  return out;
}

/** A file name for the scan; the server takes the document title from it. */
export const scanFileName = (title: string) =>
  `${
    title
      .replace(/[\\/:*?"<>|\p{Cc}]+/gu, "-")
      .trim()
      .slice(0, 120) || "Scan"
  }.pdf`;

function draw(img: ImageBitmap, turns: number, crop: Crop, maxSide: number): Promise<Blob> {
  const odd = turns % 2 === 1;
  const w = odd ? img.height : img.width;
  const h = odd ? img.width : img.height;
  const keepW = w * (1 - crop.l - crop.r);
  const keepH = h * (1 - crop.t - crop.b);
  const scale = Math.min(1, maxSide / Math.max(keepW, keepH));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(keepW * scale));
  canvas.height = Math.max(1, Math.round(keepH * scale));
  const g = canvas.getContext("2d");
  if (!g) throw new Error("This browser cannot draw the page");
  // JPEG has no transparency: without this, clear areas of a PNG would turn black
  g.fillStyle = "#fff";
  g.fillRect(0, 0, canvas.width, canvas.height);
  g.imageSmoothingQuality = "high";
  g.scale(scale, scale);
  g.translate(w / 2 - crop.l * w, h / 2 - crop.t * h);
  g.rotate((turns * Math.PI) / 2);
  g.drawImage(img, -img.width / 2, -img.height / 2);
  return new Promise((ok, fail) =>
    canvas.toBlob(
      (b) => {
        // phones allow a page only so much canvas memory: give it back now, not at the next collection
        canvas.width = canvas.height = 0;
        if (b) ok(b);
        else fail(new Error("This browser could not store the page"));
      },
      "image/jpeg",
      0.88,
    ),
  );
}

/** Read a chosen image: upright as its camera data says, at a sensible size, as JPEG. */
export async function readPhoto(file: Blob): Promise<Photo> {
  const img = await createImageBitmap(file, { imageOrientation: "from-image" });
  try {
    return { jpeg: await draw(img, 0, NO_CROP, MAX_SIDE), turns: 0, crop: NO_CROP };
  } finally {
    img.close();
  }
}

/** The page as it will be saved, no larger than `maxSide`. */
export async function renderPhoto(p: Photo, maxSide = MAX_SIDE): Promise<Blob> {
  const cut = p.crop.l + p.crop.t + p.crop.r + p.crop.b > 0;
  // untouched: keep the picture instead of compressing it once more
  if (maxSide >= MAX_SIDE && !p.turns && !cut) return p.jpeg;
  const img = await createImageBitmap(p.jpeg);
  try {
    return await draw(img, p.turns, p.crop, maxSide);
  } finally {
    img.close();
  }
}

/** Width and height from the frame header of a JPEG. */
export function jpegSize(b: Uint8Array): { w: number; h: number } {
  const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
  let i = 2;
  while (i + 9 <= b.length && b[i] === 0xff) {
    const m = b[i + 1];
    // SOF0–SOF15 without DHT, JPG and DAC, which share the range
    if (m >= 0xc0 && m <= 0xcf && m !== 0xc4 && m !== 0xc8 && m !== 0xcc)
      return { h: v.getUint16(i + 5), w: v.getUint16(i + 7) };
    i += 2 + v.getUint16(i + 2);
  }
  throw new Error("Not a JPEG image");
}

/** A PDF with one colour JPEG per page, each fitted to A4 (upright or on its side). */
export function buildPdf(jpegs: Uint8Array<ArrayBuffer>[]): Blob {
  const parts: (string | Uint8Array<ArrayBuffer>)[] = [];
  const offsets: number[] = [];
  let at = 0;
  // text parts are ASCII only, so characters are bytes
  const put = (...ps: (string | Uint8Array<ArrayBuffer>)[]) => {
    for (const p of ps) {
      parts.push(p);
      at += p.length;
    }
  };
  const obj = (n: number, ...body: (string | Uint8Array<ArrayBuffer>)[]) => {
    offsets[n] = at;
    put(`${n} 0 obj\n`, ...body, "\nendobj\n");
  };
  // 1 catalog, 2 page tree, then page, content and image of every page
  const first = (i: number) => 3 + i * 3;
  put("%PDF-1.4\n");
  obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
  obj(2, `<< /Type /Pages /Count ${jpegs.length} /Kids [${jpegs.map((_, i) => `${first(i)} 0 R`).join(" ")}] >>`);
  jpegs.forEach((jpeg, i) => {
    const { w, h } = jpegSize(jpeg);
    const [boxW, boxH] = w > h ? [841.89, 595.28] : [595.28, 841.89];
    const scale = Math.min(boxW / w, boxH / h);
    const pw = (w * scale).toFixed(2);
    const ph = (h * scale).toFixed(2);
    const n = first(i);
    const content = `q ${pw} 0 0 ${ph} 0 0 cm /Im0 Do Q`;
    obj(
      n,
      `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${pw} ${ph}] /Contents ${n + 1} 0 R /Resources << /XObject << /Im0 ${n + 2} 0 R >> >> >>`,
    );
    obj(n + 1, `<< /Length ${content.length} >>\nstream\n${content}\nendstream`);
    obj(
      n + 2,
      `<< /Type /XObject /Subtype /Image /Width ${w} /Height ${h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length ${jpeg.length} >>\nstream\n`,
      jpeg,
      "\nendstream",
    );
  });
  const xref = at;
  const size = first(jpegs.length);
  put(`xref\n0 ${size}\n0000000000 65535 f \n`);
  for (let n = 1; n < size; n++) put(`${String(offsets[n]).padStart(10, "0")} 00000 n \n`);
  put(`trailer\n<< /Size ${size} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`);
  return new Blob(parts, { type: "application/pdf" });
}

export async function photosToPdf(photos: Photo[]): Promise<Blob> {
  const jpegs: Uint8Array<ArrayBuffer>[] = [];
  // one after the other: a phone cannot hold many decoded photos at once
  for (const p of photos) jpegs.push(new Uint8Array(await (await renderPhoto(p)).arrayBuffer()));
  return buildPdf(jpegs);
}
