// The part of a page to keep and how it is to look, as the server's crops and looks APIs describe it.

/** Fractions of the page's picture. */
export type Point = [number, number];
/** Top left, top right, bottom right, bottom left. A crooked page may reach a little beyond its picture. */
export type Quad = [Point, Point, Point, Point];
export interface PageCrop {
  page: number;
  corners: Quad;
  state: "suggested" | "applied" | "dismissed";
}

export const WHOLE: Quad = [
  [0, 0],
  [1, 0],
  [1, 1],
  [0, 1],
];
const BEYOND = 0.25;

export function movePoint(q: Quad, i: number, x: number, y: number): Quad {
  const clamp = (v: number) => Math.min(Math.max(v, -BEYOND), 1 + BEYOND);
  return q.map((p, n) => (n === i ? [clamp(x), clamp(y)] : p)) as Quad;
}

/** In order around the page, not crossed and not all on one line: what the server accepts. */
export const usable = (q: Quad) =>
  q.every((p, i) => {
    const a = q[(i + 3) % 4] as Point;
    const b = q[(i + 1) % 4] as Point;
    return (b[0] - p[0]) * (a[1] - p[1]) - (b[1] - p[1]) * (a[0] - p[0]) > 0.0005;
  });

export type Look = "original" | "color" | "gray" | "bw";
export const LOOKS: readonly (readonly [Look, string])[] = [
  ["original", "As it was sent"],
  ["color", "Colour, white paper"],
  ["gray", "Grey"],
  ["bw", "Black and white"],
];
export const lookName = (l: Look) => (LOOKS.find(([k]) => k === l)?.[1] ?? l).toLowerCase();

/** `smooth`: without its creases; the page as it was sent keeps them. */
export const imageUrl = (
  id: number,
  page: number,
  cut?: Quad,
  side = 1400,
  look: Look = "original",
  smooth = false,
) => {
  const corners = cut ? `&corners=${cut.flat().join(",")}` : "";
  const how = look === "original" ? "" : `&look=${look}${smooth ? "&smooth=1" : ""}`;
  return `/api/documents/${id}/crops/${page}/image/?side=${side}${corners}${how}`;
};

/** "1", "1 and 2", "1, 2 and 5" */
export const listed = (n: number[]) => (n.length < 2 ? n.join("") : `${n.slice(0, -1).join(", ")} and ${n.at(-1)}`);
