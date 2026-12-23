import { expect, test } from "vitest";
import { nextPart } from "./parts";

const file = { name: "export.zip", size: 100 };
const job = (state: string, received: number, size = 100) => ({ state, name: "export.zip", size, received });

test("continues an unfinished upload of the same file only", () => {
  expect(nextPart(null, file, false)).toBe(0);
  expect(nextPart(job("uploading", 40), file, false)).toBe(40);
  expect(nextPart(job("uploading", 40, 99), file, false)).toBe(0);
});

test("notices that the last part arrived although the answer was lost", () => {
  expect(nextPart(job("checking", 100), file, false)).toBe(null);
  expect(nextPart(job("ready", 100), file, false)).toBe(null);
});

test("sends the file again after a finished or failed import", () => {
  expect(nextPart(job("failed", 100), file, true)).toBe(0);
  expect(nextPart(job("done", 100), file, true)).toBe(0);
});
