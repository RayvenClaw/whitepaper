import { expect, it } from "vitest";
import { buildPdf, type Crop, jpegSize, moveCorner, NO_CROP, scanFileName, turnCrop } from "./scan";

/** Start of image, an APP0 segment to skip, and a frame header. */
const jpeg = (w: number, h: number) =>
  new Uint8Array([
    ...[0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2],
    ...[0xff, 0xc0, 0, 17, 8, h >> 8, h & 255, w >> 8, w & 255, 3],
    ...[0xff, 0xd9],
  ]);

it("reads the size of a JPEG", () => {
  expect(jpegSize(jpeg(3000, 2250))).toEqual({ w: 3000, h: 2250 });
  expect(() => jpegSize(new Uint8Array([1, 2, 3]))).toThrow();
});

it("turns the cut with the page", () => {
  const c: Crop = { l: 0.1, t: 0.2, r: 0.3, b: 0.4 };
  expect(turnCrop(c)).toEqual({ l: 0.4, t: 0.1, r: 0.2, b: 0.3 });
  expect(turnCrop(turnCrop(turnCrop(turnCrop(c))))).toEqual(c);
});

it("moves one corner and keeps it on the page", () => {
  expect(moveCorner(NO_CROP, "tl", 0.25, 0.5)).toEqual({ l: 0.25, t: 0.5, r: 0, b: 0 });
  expect(moveCorner(NO_CROP, "br", 0.75, 0.5)).toEqual({ l: 0, t: 0, r: 0.25, b: 0.5 });
  expect(moveCorner(NO_CROP, "tr", 2, -1)).toEqual(NO_CROP);
  // corners cannot pass each other
  const c = moveCorner({ l: 0, t: 0, r: 0.5, b: 0 }, "bl", 0.9, 1);
  expect(c.l).toBeCloseTo(0.4);
});

it("makes a file name of any title", () => {
  expect(scanFileName("Rechnung 3.2 Müller")).toBe("Rechnung 3.2 Müller.pdf");
  expect(scanFileName("a/b:c")).toBe("a-b-c.pdf");
  expect(scanFileName("  ")).toBe("Scan.pdf");
});

it("writes a PDF whose cross-reference table is right", async () => {
  const blob = buildPdf([jpeg(1000, 2000), jpeg(2000, 1000)]);
  const buf = await new Promise<ArrayBuffer>((ok) => {
    const r = new FileReader();
    r.onload = () => ok(r.result as ArrayBuffer);
    r.readAsArrayBuffer(blob);
  });
  const text = Array.from(new Uint8Array(buf), (c) => String.fromCharCode(c)).join("");
  expect(text).toContain("/Count 2 /Kids [3 0 R 6 0 R]");
  expect(text).toContain("/MediaBox [0 0 420.94 841.89]");
  expect(text).toContain("/MediaBox [0 0 841.89 420.94]");
  const xref = Number(text.match(/startxref\n(\d+)/)?.[1]);
  expect(text.slice(xref, xref + 4)).toBe("xref");
  const rows = [...text.slice(xref).matchAll(/(\d{10}) 00000 n/g)].map((m) => Number(m[1]));
  expect(rows).toHaveLength(8);
  rows.forEach((o, i) => {
    expect(text.slice(o).startsWith(`${i + 1} 0 obj`)).toBe(true);
  });
});
