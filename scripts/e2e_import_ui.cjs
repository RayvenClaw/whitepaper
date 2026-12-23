#!/usr/bin/env node
// Browser test of the import page: sends a real paperless-ngx export and imports it, twice.
// usage: node scripts/e2e_import_ui.cjs http://localhost:8000 admin PASS export.zip
const { chromium } = require("playwright");
const [base, user, pass, zip] = process.argv.slice(2);
const shots = process.env.SHOTS || "/tmp/ui-e2e";
require("fs").mkdirSync(shots, { recursive: true });

let failed = 0;
const check = (name, ok, extra = "") => { if (!ok) failed++; console.log(`${ok ? "PASS" : "FAIL"}  ${name}${ok ? "" : "  " + extra}`); };

(async () => {
  const browser = await chromium.launch();
  const p = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const errors = [];
  p.on("pageerror", (e) => errors.push(e.message));
  await p.goto(base + "/");
  await p.fill("input[name=u]", user); await p.fill("input[name=p]", pass); await p.click("button.primary");
  await p.waitForSelector("h1:has-text('Dashboard')");
  await p.goto(base + "/upload"); await p.click("main a:has-text('Import from paperless-ngx')");
  await p.waitForSelector(".drop");
  await p.screenshot({ path: `${shots}/import-1.png` });
  const send = async () => { await p.setInputFiles("input[type=file]", zip); await p.waitForSelector("button:text-is('Import')", { timeout: 120000 }); return p.locator("main main, main").last().innerText(); };
  // the connection breaks once; the upload goes on by itself
  let broken = false;
  await p.route("**/api/import/upload/**", (r) => (broken ? r.continue() : ((broken = true), r.abort())));
  const found = await send();
  check("shows what the export contains before importing", /[1-9]\d* new documents?/.test(found), found);
  await p.screenshot({ path: `${shots}/import-2.png` });
  await p.click("button:text-is('Import')");
  await p.waitForSelector("text=Import finished", { timeout: 120000 });
  const done = await p.locator("main").last().innerText();
  check("imports all of them", /[1-9]\d* documents? imported/.test(done), done);
  await p.screenshot({ path: `${shots}/import-3.png` });
  await p.click("text=Show the documents");
  await p.waitForSelector("table.docs tbody tr");
  check("they are listed", (await p.locator("table.docs tbody tr").count()) > 0);
  await p.screenshot({ path: `${shots}/import-4.png` });
  await p.goto(base + "/upload/import"); await p.click("text=Import another export"); await p.waitForSelector(".drop");
  const again = await send();
  check("a second time nothing is new", /\b0 new documents/.test(again), again);
  await p.setViewportSize({ width: 390, height: 800 });
  check("fits on a phone", await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await p.screenshot({ path: `${shots}/import-5.png` });
  await p.click("text=Discard"); await p.waitForSelector(".drop");
  check("no script errors", !errors.length, errors.join("; "));
  await browser.close();
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
