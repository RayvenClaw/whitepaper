// Fails the build when the initial JS (entry chunk, gzipped) exceeds the budget in the performance spec.
import { readdirSync, readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";

const BUDGET = 150 * 1024;
const html = readFileSync("dist/index.html", "utf8");
const entry = [...html.matchAll(/(?:src|href)="\/(assets\/[^"]+\.js)"/g)].map((m) => m[1]);
let total = 0;
for (const f of entry) total += gzipSync(readFileSync(`dist/${f}`)).length;
console.log(`initial JS: ${(total / 1024).toFixed(1)} KB gzipped (budget ${BUDGET / 1024} KB)`);
if (total > BUDGET) {
  console.error("initial JS budget exceeded");
  process.exit(1);
}
void readdirSync;
