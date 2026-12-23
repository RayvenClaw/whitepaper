// The part of a page to keep, as the server's crops API describes it.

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

export const imageUrl = (id: number, page: number, cut?: Quad, side = 1400) =>
  `/api/documents/${id}/crops/${page}/image/?side=${side}${cut ? `&corners=${cut.flat().join(",")}` : ""}`;

/** "1", "1 and 2", "1, 2 and 5" */
export const listed = (n: number[]) => (n.length < 2 ? n.join("") : `${n.slice(0, -1).join(", ")} and ${n.at(-1)}`);
