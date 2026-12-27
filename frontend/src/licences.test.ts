// whitepaper is published under GPL-3.0-only. What is sent to browsers is part of it, so it has to go with that.
import { expect, it } from "vitest";
import own from "../package.json";
import lock from "../package-lock.json";

const FITS = [
  "MIT",
  "ISC",
  "0BSD",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "Apache-2.0",
  "Zlib",
  "Unicode-3.0",
  "GPL-3.0-only",
];

it("contains only what may be part of a work under the GPL", () => {
  const packages = lock.packages as Record<string, { license?: string; dev?: boolean }>;
  expect(packages[""]?.license).toBe("GPL-3.0-only");
  expect(own.license).toBe("GPL-3.0-only");
  const sent = Object.entries(packages).filter(([path, p]) => path && !p.dev);
  expect(sent.length).toBeGreaterThan(1);
  for (const [path, p] of sent) expect(FITS, path).toContain(p.license);
});
