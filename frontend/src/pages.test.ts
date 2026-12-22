import { expect, it } from "vitest";
import { parsePages } from "./pages";

it("reads page lists", () => {
  expect(parsePages("1-2, 4")).toEqual([[1, 2], [4]]);
  expect(parsePages("3")).toEqual([[3]]);
});

it("refuses anything else", () => {
  for (const s of ["", "0", "2-1", "1,", "a", "1-9", "-2"]) expect(parsePages(s, 5), s).toBeNull();
});
