#!/usr/bin/env node
// Browser test of the Backup page against a real Proxmox Backup Server.
// usage: node scripts/e2e_backup_ui.cjs URL ADMIN_PASS REPOSITORY FINGERPRINT PBS_PASSWORD
const { chromium } = require("playwright");
const [base, pass, repo, fp, pbsPw] = process.argv.slice(2);
let passed = 0, failed = 0;
const check = (n, ok, x = "") => { ok ? passed++ : failed++; console.log(`${ok ? "PASS" : "FAIL"}  ${n}${ok ? "" : "  " + x}`); };
(async () => {
  const b = await chromium.launch(); const p = await (await b.newContext({ viewport: { width: 1280, height: 1000 } })).newPage();
  const errors = []; p.on("pageerror", (e) => errors.push(e.message)); p.on("dialog", (d) => d.accept());
  await p.goto(base + "/"); await p.fill("input[name=u]", "admin"); await p.fill("input[name=p]", pass); await p.click("button.primary"); await p.waitForSelector("text=Dashboard");
  await p.click("aside nav a:has-text('Backup')"); await p.waitForSelector("h1:has-text('Backup')");
  check("Backup page is reachable for the administrator", true);
  await p.click("button[role=tab]:has-text('Settings')");
  await p.check("text=Back up to a Proxmox Backup Server >> input"); 
  await p.fill("input[placeholder^='backup@pbs']", repo);
  await p.fill("input[placeholder^='aa:bb']", Array(32).fill("00").join(":"));
  await p.fill("input[placeholder^='password of the user']", pbsPw);
  await p.click("button:has-text('Test connection')"); await p.waitForSelector("p.err");
  check("wrong fingerprint is reported", /fingerprint/i.test(await p.textContent("p.err")));
  await p.fill("input[placeholder^='aa:bb']", fp); await p.click("button:has-text('Test connection')"); await p.waitForFunction(() => /Connected/.test(document.body.innerText));
  check("correct fingerprint connects", true);
  await p.check("text=Encrypt backups before they leave this server >> input");
  await p.click("button:has-text('Create encryption key')"); await p.waitForSelector(".modal textarea");
  const key = await p.inputValue(".modal textarea"); check("encryption key shown once in a modal", key.includes('"fingerprint"'));
  await p.click(".modal button:has-text('I saved it')");
  await p.waitForSelector("text=Key fingerprint");
  await p.click("button:has-text('Save settings')"); await p.waitForSelector("text=Backup settings saved");
  await p.click("button[role=tab]:has-text('Overview')");
  await p.click("button:has-text('Back up now')"); await p.waitForFunction(() => !!document.querySelector("table .st.success"), null, { timeout: 120000 });
  const row = await p.locator("table >> nth=0").innerText();
  check("manual backup finished on both targets and is marked encrypted", /Proxmox/.test(row) && /Local/.test(row) && /encrypted/i.test(row), row);
  await p.click("button[role=tab]:has-text('Settings')"); await p.click("button:has-text('List snapshots')"); await p.waitForSelector("table >> text=host/");
  check("snapshots listed from the server", (await p.locator("td:has-text('host/')").count()) >= 1);
  await p.screenshot({ path: "/tmp/ui-e2e/backup.png", fullPage: true });
  check("no JavaScript errors", errors.length === 0, errors.join(";"));
  console.log(`\n${passed} passed, ${failed} failed`); await b.close(); process.exit(failed ? 1 : 0);
})().catch((e) => { console.error("crashed:", e.message.split("\n")[0]); process.exit(2); });
