import type { Entity } from "./api";

/** Black or white, whichever is easier to read on a colour like "#1f78b4" (contrast as WCAG measures it). */
export function ink(color: string): string {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const v = Number.parseInt(color.slice(i, i + 2), 16) / 255;
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  });
  const light = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return (light + 0.05) / 0.05 > 1.05 / (light + 0.05) ? "#000" : "#fff";
}

/** A tag in its colour. The server names a text colour as well, but by a rule that leaves white on light green. */
export const tagColors = (t?: Entity) =>
  t?.color && /^#[\da-f]{6}$/i.test(t.color)
    ? { background: t.color, color: ink(t.color) }
    : { background: t?.color, color: t?.text_color };
