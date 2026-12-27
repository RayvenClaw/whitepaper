// Puts a compressed copy beside every text file of the web UI, so that the server need not compress them for each visitor.
// Both kinds are needed: over plain http browsers take no brotli.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";

const files = readdirSync("dist", { recursive: true, withFileTypes: true })
  .filter((f) => f.isFile() && /\.(js|css|html|svg|txt|webmanifest)$/.test(f.name))
  .map((f) => join(f.parentPath, f.name));
let [before, after] = [0, 0];
for (const f of files) {
  const data = readFileSync(f);
  // what is this small is sent as fast without
  if (data.length < 512) continue;
  const br = brotliCompressSync(data, {
    params: { [constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_SIZE_HINT]: data.length },
  });
  writeFileSync(`${f}.br`, br);
  writeFileSync(`${f}.gz`, gzipSync(data, { level: 9 }));
  before += data.length;
  after += br.length;
}
console.log(
  `compressed ${files.length} files: ${(before / 1024).toFixed(0)} KB, with brotli ${(after / 1024).toFixed(0)} KB`,
);
