import { expect, it } from "vitest";
import { imageUrl, listed, lookName, movePoint, usable, WHOLE } from "./quad";

it("moves one corner, at most a little beyond the page", () => {
  expect(movePoint(WHOLE, 2, 0.8, 0.9)).toEqual([
    [0, 0],
    [1, 0],
    [0.8, 0.9],
    [0, 1],
  ]);
  expect(movePoint(WHOLE, 0, -3, 0.1)[0]).toEqual([-0.25, 0.1]);
});

it("knows corners that make no page", () => {
  expect(usable(WHOLE)).toBe(true);
  // the top left corner dragged past the bottom right one
  expect(usable(movePoint(WHOLE, 0, 1.1, 1.1))).toBe(false);
  expect(usable(movePoint(WHOLE, 0, 1, 0))).toBe(false);
});

it("addresses the picture of a page", () => {
  expect(imageUrl(7, 2)).toBe("/api/documents/7/crops/2/image/?side=1400");
  expect(imageUrl(7, 2, WHOLE, 300)).toBe("/api/documents/7/crops/2/image/?side=300&corners=0,0,1,0,1,1,0,1");
  expect(imageUrl(7, 2, undefined, 300, "bw")).toBe("/api/documents/7/crops/2/image/?side=300&look=bw");
  expect(imageUrl(7, 2, undefined, 300, "bw", true)).toBe("/api/documents/7/crops/2/image/?side=300&look=bw&smooth=1");
  expect(imageUrl(7, 2, undefined, 300, "original", true)).toBe("/api/documents/7/crops/2/image/?side=300");
  expect(lookName("bw")).toBe("black and white");
});

it("lists pages in words", () => {
  expect([[3], [1, 2], [1, 2, 5]].map(listed)).toEqual(["3", "1 and 2", "1, 2 and 5"]);
});
