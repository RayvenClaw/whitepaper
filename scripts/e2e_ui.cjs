#!/usr/bin/env node
// Browser end-to-end test of the web UI (Playwright + headless Chromium).
// usage: scripts/fixtures.py /tmp/fx && node scripts/e2e_ui.cjs http://localhost:8203 admin 'admin-pass-1' /tmp/fx
const { chromium } = require("playwright");
const crypto = require("crypto");
const [base, user, pass, fx = "/tmp/fx"] = process.argv.slice(2);
const shots = process.env.SHOTS || "/tmp/ui-e2e";
require("fs").mkdirSync(shots, { recursive: true });

const b32 = (s) => { const a = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"; let bits = ""; for (const c of s.toUpperCase()) bits += a.indexOf(c).toString(2).padStart(5, "0"); const o = []; for (let i = 0; i + 8 <= bits.length; i += 8) o.push(parseInt(bits.slice(i, i + 8), 2)); return Buffer.from(o); };
const totp = (secret, off = 0) => { const step = Math.floor(Date.now() / 30000) + off; const buf = Buffer.alloc(8); buf.writeBigUInt64BE(BigInt(step)); const h = crypto.createHmac("sha1", b32(secret)).update(buf).digest(); const o = h[19] & 15; return String((h.readUInt32BE(o) & 0x7fffffff) % 1000000).padStart(6, "0"); };

let passed = 0, failed = 0;
const check = (name, ok, extra = "") => { (ok ? passed++ : failed++); console.log(`${ok ? "PASS" : "FAIL"}  ${name}${ok ? "" : "  " + extra}`); };

(async () => {
  const browser = await chromium.launch();
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  const p = await ctx.newPage();
  const errors = [];
  p.on("pageerror", (e) => errors.push("pageerror: " + e.message));
  let answer = true;
  p.on("dialog", (d) => (answer ? d.accept(d.type() === "prompt" ? "Meine Ansicht" : undefined) : d.dismiss()));
  const login = async (u, pw, code) => {
    await p.goto(base + "/"); await p.waitForSelector("input[name=u]");
    await p.fill("input[name=u]", u); await p.fill("input[name=p]", pw); await p.click("button.primary");
    if (code) { await p.waitForSelector("input[name=c]"); await p.fill("input[name=c]", code); await p.click("button.primary"); }
  };
  const toastText = async () => (await p.locator(".toast").allTextContents()).join(" | ");

  // ---- sign in
  await login(user, "wrong-password-x");
  await p.waitForSelector(".toast.err");
  check("bad password is refused with a message", /Unable to log in/.test(await toastText()));
  await login(user, pass);
  await p.waitForSelector("text=Dashboard");
  check("sign in works, cookie is HttpOnly", (await ctx.cookies()).some((c) => c.name === "wp_session" && c.httpOnly) && !(await p.evaluate(() => document.cookie.includes("wp_session"))));

  // ---- taxonomy
  await p.goto(base + "/manage"); await p.waitForSelector("text=Manage");
  await p.click("button:has-text('New')"); await p.fill(".modal input[type=text]", "Rechnung");
  await p.selectOption(".modal select", { label: "Any word" }); await p.locator(".modal input[type=text]").nth(1).fill("rechnung"); await p.click(".modal button.primary");
  await p.waitForSelector("td:has-text('Rechnung')");
  await p.click("button[role=tab]:has-text('Correspondents')"); await p.click("button:has-text('New')"); await p.fill(".modal input[type=text]", "Stadtwerke München");
  await p.selectOption(".modal select", { label: "Exact" }); await p.locator(".modal input[type=text]").nth(1).fill("Stadtwerke"); await p.click(".modal button.primary");
  await p.waitForSelector("td:has-text('Stadtwerke München')");
  check("tag and correspondent created with matching rules", true);

  // ---- upload (German scan + English text PDF) and OCR
  await p.goto(base + "/upload"); await p.waitForSelector(".drop");
  await p.setInputFiles("input[type=file]", [`${fx}/rechnung_stadtwerke.png`, `${fx}/quartalsbericht.pdf`, `${fx}/rechnung_gedreht.png`]);
  await p.waitForFunction(() => document.querySelectorAll(".uploads .st.success").length >= 3, null, { timeout: 120000 }).catch(() => {});
  const ups = await p.locator(".uploads li").allTextContents();
  check("three uploads reach SUCCESS", ups.length === 3 && ups.every((t) => /success/i.test(t)), ups.join(" || "));
  await p.screenshot({ path: `${shots}/upload.png` });

  // ---- list, search (umlauts), auto-matching
  await p.goto(base + "/documents"); await p.waitForSelector("table.docs .c-title a");
  check("three documents listed", (await p.locator("table.docs tbody tr").count()) === 3);
  check("auto-matched correspondent and tag shown", /Stadtwerke München/.test(await p.locator("table.docs").innerText()) && /Rechnung/.test(await p.locator("table.docs").innerText()));
  await p.fill("input[type=search]", "hohe"); await p.keyboard.press("Enter"); await p.waitForTimeout(900);
  check("search ignores diacritics (\"hohe\" finds \"Höhe\" in the OCR text)", (await p.locator("table.docs .c-title a").count()) >= 1);
  await p.fill("input[type=search]", "Stadtwerke"); await p.keyboard.press("Enter"); await p.waitForTimeout(900);
  const hits = await p.locator("table.docs .c-title a").count();
  check("full-text search with highlights", hits >= 2 && (await p.locator(".hl .match").count()) >= 1, `hits=${hits}`);
  await p.screenshot({ path: `${shots}/search.png` });

  // ---- document detail: edit, note, custom field, share link
  await p.click("table.docs .c-title a >> nth=0"); await p.waitForSelector(".detail");
  await p.fill("input[maxlength='128']", "Stadtwerke Januar 2025"); await p.fill("input[type=number]", "4711");
  await p.click("button:has-text('Save')"); await p.waitForSelector("text=Saved");
  await p.locator("details:has-text('Notes') summary").click(); await p.fill("textarea", "Notiz zum Beleg"); await p.click("button:has-text('Add')"); await p.waitForSelector(".note");
  await p.click("button:has-text('Share link')"); await p.click(".modal button:has-text('Create link')"); await p.waitForSelector("input[aria-label='Share link']");
  const link = await p.inputValue("input[aria-label='Share link']");
  const shared = await ctx.request.get(link);
  check("document edited, note added, share link serves the file", /^application\/pdf/.test(shared.headers()["content-type"] || "") && shared.status() === 200, `${shared.status()}`);
  await p.click(".modal button:has-text('Revoke')"); await p.waitForFunction(() => !document.querySelector("input[aria-label='Share link']"));
  check("revoked share link stops working", (await ctx.request.get(link)).status() === 404);
  await p.click(".modal button:has-text('Close')");
  await p.screenshot({ path: `${shots}/detail.png` });

  // ---- somebody else changes the same document meanwhile, and buttons are pressed twice
  const elsewhere = (method, path, json) => p.evaluate(async ([m, u, j]) => { const r = await fetch(u, { method: m, headers: { "X-Requested-With": "x", "Content-Type": "application/json" }, body: j && JSON.stringify(j) }); return r.status === 204 ? null : r.json(); }, [method, path, json]);
  const docApi = `/api/documents/${p.url().split("/").pop()}/`;
  const theirTag = await elsewhere("POST", "/api/tags/", { name: "Von anderswo" });
  await p.reload(); await p.waitForSelector(".detail");
  const first = await elsewhere("GET", docApi);
  await elsewhere("PATCH", docApi, { correspondent: null, tags: [...first.tags, theirTag.id] });
  await p.fill("input[maxlength='128']", "Stadtwerke Jänner 2025"); await p.click("button:has-text('Save')"); await p.waitForSelector(".toast:has-text('Saved')");
  const both = await elsewhere("GET", docApi);
  check("saving a title leaves alone what was changed elsewhere", both.title === "Stadtwerke Jänner 2025" && both.correspondent === null && both.tags.includes(theirTag.id), JSON.stringify([both.title, both.correspondent, both.tags]));
  await elsewhere("PATCH", docApi, { correspondent: first.correspondent, tags: first.tags });
  await p.locator("details:has-text('Notes') summary").click(); await p.fill("textarea", "Nur einmal");
  await p.route("**/notes/", async (r) => { await new Promise((ok) => setTimeout(ok, 400)); await r.continue(); });
  await p.locator("button:text-is('Add')").dblclick({ force: true }); await p.waitForSelector(".note:has-text('Nur einmal')"); await p.waitForTimeout(600); await p.unroute("**/notes/");
  check("a double click adds one note", (await elsewhere("GET", docApi)).notes.filter((n) => n.note === "Nur einmal").length === 1);
  await elsewhere("DELETE", `/api/tags/${theirTag.id}/`);
  await p.reload(); await p.waitForSelector(".detail");
  await ctx.setOffline(true); await p.fill("input[maxlength='128']", "ohne Netz"); await p.click("button:has-text('Save')"); await p.waitForSelector(".toast.err");
  check("a lost connection is said in plain words", /No connection to the server/.test(await toastText()), await toastText());
  await ctx.setOffline(false); await p.fill("input[maxlength='128']", "Stadtwerke Januar 2025"); await p.click("button:has-text('Save')"); await p.waitForSelector(".toast:has-text('Saved')");

  // ---- a backup that failed
  await p.route("**/api/backup/", (r) => r.fulfill({ json: { last_run: { id: 1, status: "failed", error: "disk full" } } }));
  const back = p.url(); await p.goto(base + "/"); await p.waitForSelector("[role=alert]:has-text('disk full')");
  await p.unroute("**/api/backup/"); await p.reload(); await p.waitForSelector("h1:has-text('Dashboard')"); await p.waitForTimeout(400);
  check("the dashboard says when the last backup failed, and only then", (await p.locator("[role=alert]").count()) === 0);
  await p.goto(back); await p.waitForSelector(".detail");

  // ---- unsaved input: stay on "no", leave on "yes"
  const here = p.url();
  await p.fill("input[maxlength='128']", "not saved"); answer = false; await p.click("aside a:has-text('Tasks')"); await p.waitForTimeout(300);
  const stayed = p.url() === here && (await p.inputValue("input[maxlength='128']")) === "not saved"; answer = true;
  await p.click("aside a:has-text('Documents')"); await p.waitForSelector("h1:has-text('Documents')");
  check("unsaved changes are asked about before leaving", stayed);

  // ---- custom field, created in the UI, set on several documents, filtered by
  await p.goto(base + "/manage"); await p.click("button[role=tab]:has-text('Custom fields')"); await p.click("button:has-text('New custom field')");
  await p.fill(".modal input[type=text]", "Betrag netto"); await p.selectOption(".modal select", "float"); await p.click(".modal button.primary"); await p.waitForSelector("td:has-text('Betrag netto')");
  await p.goto(base + "/documents"); await p.waitForSelector("table.docs .c-title a");
  for (const n of [0, 1]) await p.locator("tbody input[type=checkbox]").nth(n).check();
  await p.click(".bulk button:has-text('Custom field')"); await p.fill(".modal input[type=number]", "42.5"); await p.click(".modal button.primary"); await p.waitForSelector(".toast:has-text('2 documents changed')");
  await p.click("button:has-text('More filters')"); await p.selectOption(".more form select", { label: "Betrag netto" }); await p.selectOption(".more select[aria-label=Condition]", "gte");
  await p.fill(".more input[aria-label=Value]", "40"); await p.click(".more button:has-text('Apply')"); await p.waitForSelector(".active-filters"); await p.waitForTimeout(600);
  check("custom field created, set in bulk and used as a filter", (await p.locator("table.docs .c-title a").count()) === 2);
  await p.click("button:has-text('Clear filters')"); await p.selectOption("select[aria-label='Document type']", "none"); await p.waitForTimeout(600);
  check("filter for documents without a type", (await p.locator("table.docs .c-title a").count()) === 3);

  // ---- going through a list
  await p.goto(base + "/documents"); await p.waitForSelector("table.docs .c-title a"); await p.click("table.docs .c-title a >> nth=0"); await p.waitForSelector(".queue");
  await p.click(".queue button:has-text('Next')"); await p.waitForSelector(".queue:has-text('2 of 3')");
  check("next document of the list", true);

  // ---- several at once with Shift; the menu counts what waits
  await p.goto(base + "/documents"); await p.waitForSelector("table.docs .c-title a");
  await p.locator("tbody input[type=checkbox]").nth(0).click(); await p.locator("tbody input[type=checkbox]").nth(2).click({ modifiers: ["Shift"] });
  check("Shift ticks all in between", /^3 selected/.test(await p.locator(".bulk b").innerText()));
  await p.evaluate(() => fetch("/api/tags/", { method: "POST", headers: { "X-Requested-With": "whitepaper", "Content-Type": "application/json" }, body: JSON.stringify({ name: "Eingang", is_inbox_tag: true }) })); await p.reload(); await p.waitForSelector("table.docs .c-title a");
  await p.locator("tbody input[type=checkbox]").nth(0).click(); await p.selectOption(".bulk select[aria-label='Add tag']", { label: "Eingang" });
  const counted = (n) => p.waitForFunction((n) => { const c = [...document.querySelectorAll("aside a")].find((a) => /Inbox/.test(a.textContent))?.querySelector(".count"); return n ? c?.textContent.startsWith(String(n)) : !c; }, n, { timeout: 5000 }).then(() => true, () => false);
  const up = await counted(1); await p.click("aside a:has-text('Inbox')"); await p.waitForSelector("h1:has-text('Inbox')"); await p.waitForFunction(() => document.querySelectorAll("table.docs .c-title a").length === 1); await p.click("table.docs .c-title a"); await p.click("button:has-text('Remove from inbox')");
  check("the menu counts what is in the inbox, and at once", up && (await counted(0)));

  // ---- by keyboard: find from anywhere, shortcuts, and none of them while typing
  await p.goto(base + "/dashboard"); await p.waitForSelector("h1:has-text('Dashboard')"); await p.keyboard.press("Control+k"); await p.waitForSelector(".finder input:focus");
  await p.keyboard.type("munch"); await p.waitForSelector(".finder [role=option]:has-text('Correspondent')"); const offered = await p.locator(".finder [role=option]").allInnerTexts();
  check("the finder knows labels and documents", offered.some((x) => /Stadtwerke München\nCorrespondent/.test(x)) && offered.some((x) => /^Search all/.test(x)), offered.join(" | "));
  await p.fill(".finder input", "revenue"); await p.waitForSelector(".finder [role=option]:has(img)"); await p.keyboard.press("Enter"); await p.waitForSelector(".detail");
  check("Enter opens the document found", (await p.locator(".finder").count()) === 0 && /quartalsbericht/.test(await p.locator(".meta h1").innerText()));
  await p.keyboard.press("e"); await p.keyboard.press("End"); await p.keyboard.type(" gd?"); await p.keyboard.press("Control+s"); await p.waitForSelector(".toast:has-text('Saved')");
  check("letters typed in a field are letters, and Ctrl+S saves", /documents\/\d+$/.test(p.url()) && (await p.locator(".modal").count()) === 0 && /gd\?$/.test(await p.locator(".meta h1").innerText()));
  await p.locator(".meta h1").click(); await p.keyboard.press("Escape"); await p.evaluate(() => document.activeElement.blur()); await p.keyboard.press("?"); await p.waitForSelector("dl.keys"); await p.keyboard.press("g"); await p.keyboard.press("Escape");
  await p.keyboard.press("g"); await p.keyboard.press("t"); await p.waitForSelector("h1:has-text('Tasks')");
  check("shortcuts are listed, and lead to pages", true);

  // ---- deleting can be taken back at once; everything a filter finds is chosen, not only the page
  await p.goto(base + "/documents"); await p.waitForSelector("table.docs .c-title a"); await p.click("table.docs .c-title a >> nth=0"); await p.waitForSelector(".savebar"); const gone = p.url();
  await p.click(".savebar button:has-text('Delete')"); await p.waitForSelector(".toast button:has-text('Undo')"); const status = async () => (await ctx.request.get(gone.replace("/documents/", "/api/documents/") + "/")).status();
  const away = await status(); await p.click(".toast button:has-text('Undo')"); await p.waitForURL(gone); await p.waitForSelector(".savebar");
  check("a deleted document comes back with Undo", away === 404 && (await status()) === 200, String(away));
  await p.evaluate(async () => { const h = { "X-Requested-With": "whitepaper", "Content-Type": "application/json" }; const me = await (await fetch("/api/ui_settings/")).json(); await fetch("/api/ui_settings/", { method: "POST", headers: h, body: JSON.stringify({ settings: { ...me.settings, whitepaper: { ...me.settings.whitepaper, pageSize: 2 } } }) }); });
  await p.goto(base + "/documents"); await p.waitForSelector("table.docs .c-title a"); await p.keyboard.press("a"); await p.waitForSelector(".bulk"); const some = await p.locator(".bulk b").innerText();
  await p.click(".bulk button:has-text('Select all 3')"); check("all that was found is selected, not only this page", /^2 selected/.test(some) && /^3 selected/.test(await p.locator(".bulk b").innerText()));
  await p.click(".bulk button:has-text('Delete')"); await p.waitForSelector("main :text('No documents match')"); await p.click(".toast button:has-text('Undo')"); await p.waitForSelector("table.docs .c-title a");
  await p.keyboard.press("n"); await p.waitForSelector(".pager:has-text('Page 2 / 2')");
  const turned = await p.waitForFunction(() => document.querySelectorAll("table.docs tbody tr").length === 1, null, { timeout: 5000 }).catch(() => null); check("several come back, too, and N turns the page", !!turned);
  await p.selectOption(".pager select", "25"); await p.waitForFunction(() => document.querySelectorAll("table.docs tbody tr").length === 3);

  // ---- bulk edit, trash, restore
  await p.goto(base + "/documents"); await p.waitForSelector("table.docs .c-title a");
  await p.check(".listhead input[type=checkbox]"); await p.waitForSelector(".bulk");
  await p.click(".bulk button:has-text('Delete')"); await p.waitForSelector("main :text('No documents match')");
  await p.goto(base + "/trash"); await p.waitForSelector("table tbody tr");
  check("bulk delete moves documents to the trash", (await p.locator("table tbody tr").count()) === 3);
  await p.locator("tbody input[type=checkbox]").first().check(); await p.click("button:has-text('Restore selected')"); await p.waitForSelector(".toast:has-text('Restored')");
  await p.goto(base + "/documents"); await p.waitForSelector("table.docs .c-title a");
  check("restore brings a document back", (await p.locator("table.docs tbody tr").count()) === 1);

  // ---- saved view appears in the sidebar
  await p.fill("input[type=search]", "Stadtwerke"); await p.keyboard.press("Enter"); await p.waitForTimeout(600);
  await p.click("button:has-text('Save view')"); await p.fill(".modal input", "Strom"); await p.click(".modal button.primary"); await p.waitForSelector("aside .views a:has-text('Strom')");
  check("saved view listed in the sidebar", true);
  // opened, narrowed down and put in its own place
  await p.goto(base + "/documents"); await p.click("aside .views a:has-text('Strom')"); await p.waitForTimeout(600);
  await p.fill("input[type=search]", "Stadtwerke Rechnung"); await p.keyboard.press("Enter"); await p.waitForTimeout(600);
  await p.click("button:has-text('Save view')"); await p.waitForSelector(".modal button:has-text('Change view')"); await p.fill(".modal input", "Stromrechnungen"); await p.click(".modal button.primary"); await p.waitForSelector("aside .views a:has-text('Stromrechnungen')");
  const views = (await (await ctx.request.get(base + "/api/saved_views/")).json()).results;
  check("a view is changed instead of made twice", views.length === 1 && views[0].filter_rules.some((r) => r.value === "Stadtwerke Rechnung"), JSON.stringify(views));
  await p.goto(base + "/manage"); await p.click("button[role=tab]:has-text('Saved views')");
  await p.click("tr:has-text('Stromrechnungen') button:has-text('Rename')"); await p.waitForSelector("tr:has-text('Meine Ansicht')");
  await p.click("tr:has-text('Meine Ansicht') button:has-text('Delete')"); await p.waitForSelector("td:has-text('No saved views')");
  check("saved view deleted, gone from the sidebar", (await p.locator("aside .views").count()) === 0);

  // ---- scan: two photographed pages, one turned, one cropped, saved as one PDF
  await p.goto(base + "/upload"); await p.click("main a:has-text('Scan with the camera')"); await p.waitForSelector("h1:has-text('Scan pages')");
  await p.setInputFiles("input[type=file][multiple]", [`${fx}/rechnung_stadtwerke.png`, `${fx}/rechnung_gedreht.png`]);
  await p.waitForFunction(() => document.querySelectorAll(".scans img").length === 2);
  await p.locator(".scans li").nth(1).locator("button[aria-label='Turn right']").click();
  await p.locator(".scans li").nth(0).locator("button:has-text('Crop')").click(); await p.waitForSelector(".crop img");
  const corner = await p.locator(".crop button[aria-label='Bottom right corner']").boundingBox(); const paper = await p.locator(".crop img").boundingBox();
  await p.mouse.move(corner.x + corner.width / 2, corner.y + corner.height / 2); await p.mouse.down(); await p.mouse.move(corner.x + corner.width / 2, paper.y + paper.height * 0.9, { steps: 4 }); await p.mouse.up();
  await p.screenshot({ path: `${shots}/scan-crop.png` });
  await p.click(".modal button.primary"); await p.waitForTimeout(500);
  await p.screenshot({ path: `${shots}/scan.png` });
  answer = false; await p.click("aside a:has-text('Tasks')"); await p.waitForTimeout(300);
  check("scanned pages are not left without asking", (await p.locator(".scans li").count()) === 2); answer = true;
  await p.fill("form input[maxlength='120']", "Zwei Seiten 1.2");
  await p.route("**/api/documents/post_document/", (r) => r.abort()); await p.click("button:has-text('as PDF')"); await p.waitForSelector(".toast:has-text('still here')");
  check("a failed upload keeps the pages", (await p.locator(".scans li").count()) === 2);
  await p.unroute("**/api/documents/post_document/"); await p.click("button:has-text('as PDF')"); await p.waitForSelector(".uploads .st.success", { timeout: 120000 });
  await p.click(".uploads a:has-text('open document')"); await p.waitForSelector(".detail");
  const scan = await (await ctx.request.get(`${base}/api/documents/${p.url().match(/documents\/(\d+)/)[1]}/`)).json();
  check("photographed pages become one searchable document", scan.title === "Zwei Seiten 1.2" && scan.page_count === 2 && /Stadtwerke/.test(scan.content), JSON.stringify([scan.title, scan.page_count, scan.content?.slice(0, 200)]));

  // ---- a photo of a sheet lying askew on a table: proposed cut, adjusted by hand, undone; the same inside a PDF
  const photo = Buffer.from((await p.evaluate(async (src) => {
    const img = new Image(); img.src = src; await img.decode();
    const c = document.createElement("canvas"); c.width = 1500; c.height = 2000; const g = c.getContext("2d");
    for (let x = 0; x < 1500; x += 30) { g.fillStyle = (x / 30) % 2 ? "#6f4a2a" : "#7d5532"; g.fillRect(x, 0, 30, 2000); }
    g.translate(750, 1000); g.rotate(0.07); const h = (1000 * img.height) / img.width; g.drawImage(img, -500, -h / 2, 1000, h);
    return c.toDataURL("image/jpeg", 0.9);
  }, "data:image/png;base64," + require("fs").readFileSync(`${fx}/rechnung_stadtwerke.png`).toString("base64"))).split(",")[1], "base64");
  const docId = () => p.url().match(/documents\/(\d+)/)[1];
  const thumbShape = async (id) => p.evaluate(async (u) => { const b = await createImageBitmap(await (await fetch(u, { cache: "no-store" })).blob()); return b.width / b.height; }, `${base}/api/documents/${id}/thumb/`);
  const cropState = async (id) => (await (await ctx.request.get(`${base}/api/documents/${id}/crops/`)).json()).pages.map((c) => `${c.page}:${c.state}`).join();
  const reread = async (id, before) => { for (let i = 0; i < 120; i++) { if ((await (await ctx.request.get(`${base}/api/documents/${id}/`)).json()).modified !== before) return; await p.waitForTimeout(500); } };
  const modified = async (id) => (await (await ctx.request.get(`${base}/api/documents/${id}/`)).json()).modified;
  await p.goto(base + "/upload"); await p.setInputFiles("input[type=file]", { name: "foto.jpg", mimeType: "image/jpeg", buffer: photo });
  await p.waitForSelector(".proposal .pair img >> nth=1", { timeout: 120000 }); await p.waitForFunction(() => [...document.querySelectorAll(".proposal img")].every((i) => i.complete && i.naturalWidth));
  await p.screenshot({ path: `${shots}/crop-proposal.png` });
  await p.click(".uploads a:has-text('open document')"); await p.waitForSelector(".detail .proposal");
  const cid = docId(); const whole = await thumbShape(cid); let was = await modified(cid);
  check("a photo with a table around the sheet is stored whole, with a proposal", Math.abs(whole - 0.75) < 0.01 && (await cropState(cid)) === "1:suggested", `${whole}`);
  await p.click(".proposal button:has-text('Adjust')"); await p.waitForSelector(".quad button");
  const tl = await p.locator(".quad button[aria-label='Top left corner']").boundingBox();
  await p.mouse.move(tl.x + tl.width / 2, tl.y + tl.height / 2); await p.mouse.down(); await p.mouse.move(tl.x + tl.width / 2 + 300, tl.y + 600, { steps: 4 });
  await p.mouse.move(tl.x + tl.width / 2 + 2, tl.y + tl.height / 2 + 2, { steps: 4 }); await p.mouse.up(); await p.keyboard.press("ArrowUp");
  await p.screenshot({ path: `${shots}/crop-adjust.png` });
  await p.click(".modal button.primary"); await p.waitForSelector(".toast:has-text('Cut to fit')"); await reread(cid, was);
  const cutShape = await thumbShape(cid); const cutDoc = await (await ctx.request.get(`${base}/api/documents/${cid}/`)).json();
  check("accepting it cuts the document to the sheet and reads it", Math.abs(cutShape - 0.707) < 0.03 && /Stadtwerke/.test(cutDoc.content) && (await cropState(cid)) === "1:applied", `${cutShape}`);
  check("the original is kept", (await (await ctx.request.get(`${base}/api/documents/${cid}/download/?original=true`)).body()).equals(photo));
  await p.waitForFunction(() => !document.querySelector("details summary .badge"), null, { timeout: 60000 });
  await p.screenshot({ path: `${shots}/crop-done.png` });
  await p.click("summary:has-text('File tools')"); was = await modified(cid); await p.click("button:has-text('Undo cut')"); await reread(cid, was);
  check("a cut can be undone and is not proposed again", Math.abs((await thumbShape(cid)) - whole) < 0.01 && (await cropState(cid)) === "1:dismissed");
  await p.goto(base + "/upload/scan"); await p.setInputFiles("input[type=file][multiple]", [{ name: "a.png", mimeType: "image/png", buffer: require("fs").readFileSync(`${fx}/rechnung_stadtwerke.png`) }, { name: "b.jpg", mimeType: "image/jpeg", buffer: photo }]);
  await p.waitForFunction(() => document.querySelectorAll(".scans img").length === 2); await p.click("button:has-text('as PDF')"); await p.waitForSelector(".proposal:has-text('Page 2 does')", { timeout: 120000 });
  await p.click(".uploads a:has-text('open document')"); await p.waitForSelector(".detail .proposal"); const pid = docId(); was = await modified(pid);
  await p.click(".proposal button:has-text('Cut to fit')"); await p.waitForSelector(".toast:has-text('Cut to fit')"); await reread(pid, was);
  check("only the page of a PDF that does not fit is cut", (await cropState(pid)) === "2:applied");

  // cut on the upload page and opened at once: the preview is replaced when the new file is there
  let loaded = 0; const previews = (r) => { if (/\/preview\//.test(r.url())) loaded = Date.now(); }; p.on("request", previews);
  await p.goto(base + "/upload"); await p.setInputFiles("input[type=file]", { name: "foto2.jpg", mimeType: "image/jpeg", buffer: Buffer.concat([photo, Buffer.from("x")]) });
  await p.click(".proposal button:has-text('Cut to fit')", { timeout: 120000 }); await p.waitForSelector(".toast:has-text('Cut to fit')");
  await p.click(".uploads a:has-text('open document')"); await p.waitForSelector(".detail .preview :is(iframe, img)"); const oid = docId();
  await p.waitForFunction(() => !document.querySelector("details summary .badge"), null, { timeout: 120000 }); await p.waitForTimeout(1500);
  p.off("request", previews); const made = Date.parse(await modified(oid));
  check("a document opened while it is being cut ends up showing the cut", loaded > made && (await cropState(oid)) === "1:applied" && Math.abs((await thumbShape(oid)) - 0.707) < 0.03, `${loaded} ${made}`);

  // ---- a badly lit photo is cleaned up on request: looks to compare, one page or all, undone, several documents
  const dim = Buffer.from((await p.evaluate(async (src) => {
    const img = new Image(); img.src = src; await img.decode();
    const c = document.createElement("canvas"); c.width = 1240; c.height = 1754; const g = c.getContext("2d");
    g.fillStyle = "#fff"; g.fillRect(0, 0, 1240, 1754); g.drawImage(img, 0, 0, 1240, (1240 * img.height) / img.width);
    g.globalCompositeOperation = "multiply"; const l = g.createLinearGradient(0, 0, 1240, 900);
    l.addColorStop(0, "#e8d9bd"); l.addColorStop(0.5, "#c9b591"); l.addColorStop(0.56, "#87775c"); l.addColorStop(1, "#6d5f49"); g.fillStyle = l; g.fillRect(0, 0, 1240, 1754);
    return c.toDataURL("image/jpeg", 0.8);
  }, "data:image/png;base64," + require("fs").readFileSync(`${fx}/rechnung_stadtwerke.png`).toString("base64"))).split(",")[1], "base64");
  const lookState = async (id) => (await (await ctx.request.get(`${base}/api/documents/${id}/looks/`)).json()).pages.map((c) => `${c.page}:${c.look}${c.smooth ? "+smooth" : ""}`).join();
  const white = async (id) => p.evaluate(async (u) => {
    const b = await createImageBitmap(await (await fetch(u, { cache: "no-store" })).blob()); const c = new OffscreenCanvas(b.width, b.height); const g = c.getContext("2d"); g.drawImage(b, 0, 0);
    const d = g.getImageData(0, 0, b.width, b.height).data; let n = 0; for (let i = 0; i < d.length; i += 4) n += d[i] > 245 && d[i + 1] > 245 && d[i + 2] > 245; return n / (d.length / 4);
  }, `${base}/api/documents/${id}/thumb/`);
  const cleaned = async (id, before) => { await reread(id, before); await p.waitForFunction(() => !document.querySelector("details summary .badge"), null, { timeout: 60000 }); };
  const openLooks = async () => {
    await p.click("button:has-text('Clean up scan…')"); await p.waitForFunction(() => [...document.querySelectorAll(".looks .choice img")].filter((i) => i.complete && i.naturalWidth).length === 4, null, { timeout: 60000 });
  };
  await p.goto(base + "/upload/scan"); await p.setInputFiles("input[type=file][multiple]", [1, 2].map((n) => ({ name: `d${n}.jpg`, mimeType: "image/jpeg", buffer: Buffer.concat([dim, Buffer.from(String(n))]) })));
  await p.waitForFunction(() => document.querySelectorAll(".scans img").length === 2); await p.click("button:has-text('as PDF')");
  await p.click(".uploads a:has-text('open document')", { timeout: 120000 }); await p.waitForSelector(".detail .preview :is(iframe, img)"); const did = docId();
  check("a badly lit scan is stored as it was sent", (await white(did)) < 0.05 && (await lookState(did)) === "");
  await p.click("summary:has-text('File tools')"); await openLooks();
  await p.waitForSelector(".looks .large img"); await p.screenshot({ path: `${shots}/clean-up.png` });
  await p.click(".looks .choice label:has-text('Colour')"); await p.waitForSelector(".looks .large img[alt*='colour']"); await p.screenshot({ path: `${shots}/clean-up-colour.png` });
  was = await modified(did); await p.click(".modal button:has-text('Only page 1')"); await p.waitForSelector(".toast:has-text('Cleaning up')"); await cleaned(did, was);
  check("one page is cleaned up in colour", (await lookState(did)) === "1:color" && (await white(did)) > 0.8, `${await lookState(did)} ${await white(did)}`);
  await openLooks(); await p.click(".looks .choice label:has-text('Black and white')"); was = await modified(did); await p.click(".modal button:has-text('Apply to all 2 pages')"); await cleaned(did, was);
  const clean = await (await ctx.request.get(`${base}/api/documents/${did}/`)).json();
  check("all pages become black and white and are read again", (await lookState(did)) === "1:bw,2:bw" && (await white(did)) > 0.8 && /Stadtwerke/.test(clean.content), await lookState(did));
  await p.waitForTimeout(1500); await p.screenshot({ path: `${shots}/clean-up-done.png` });
  was = await modified(did); await p.click("button:has-text('Undo clean-up')"); await cleaned(did, was);
  check("cleaning up can be undone", (await lookState(did)) === "" && (await white(did)) < 0.05);
  await p.setViewportSize({ width: 390, height: 844 }); await p.reload(); await p.click("summary:has-text('File tools')"); await openLooks();
  check("the looks fit on a phone", await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth && document.querySelector(".modal").scrollWidth <= document.querySelector(".modal").clientWidth));
  await p.screenshot({ path: `${shots}/clean-up-phone.png` }); await p.keyboard.press("Escape"); await p.setViewportSize({ width: 1280, height: 900 });
  await p.goto(base + "/upload"); await p.setInputFiles("input[type=file]", { name: "nur-text.pdf", mimeType: "application/pdf", buffer: Buffer.concat([require("fs").readFileSync(`${fx}/quartalsbericht.pdf`), Buffer.from("\n")]) });
  await p.click(".uploads a:has-text('open document')", { timeout: 120000 }); await p.waitForSelector("summary:has-text('File tools')"); const asked = p.waitForResponse((r) => /\/looks\//.test(r.url())); await p.reload(); await asked;
  await p.click("summary:has-text('File tools')"); await p.waitForSelector("button:has-text('Cut page…')");
  check("a document of text is not offered to be cleaned up", (await p.locator("button:has-text('Clean up scan…')").count()) === 0);
  await p.goto(`${base}/documents`); await p.waitForSelector("table.docs .c-title a"); await p.check(".listhead input[type=checkbox]"); await p.waitForSelector(".bulk"); was = await modified(did);
  await p.screenshot({ path: `${shots}/clean-up-bulk.png` });
  await p.selectOption(".bulk select[aria-label='Clean up scans']", { label: "Grey" }); await p.waitForSelector(".toast:has-text('being changed')"); await reread(did, was);
  check("several documents are cleaned up at once", (await lookState(did)) === "1:gray,2:gray");
  await p.goto(`${base}/documents`); await p.waitForSelector("table.docs .c-title a"); await p.check(".listhead input[type=checkbox]"); await p.waitForSelector(".bulk"); was = await modified(did);
  await p.selectOption(".bulk select[aria-label='Clean up scans']", { label: "Black and white, smoothed" }); await reread(did, was);
  check("several documents are smoothed out at once", (await lookState(did)) === "1:bw+smooth,2:bw+smooth", await lookState(did));

  // ---- a letter that was folded and lies in waves is made flat: previews, then the page and its text
  const waves = Buffer.from((await p.evaluate(async (src) => {
    const img = new Image(); img.src = src; await img.decode();
    const c = document.createElement("canvas"); c.width = 1240; c.height = 1754; const g = c.getContext("2d");
    g.fillStyle = "#f4f1ea"; g.fillRect(0, 0, 1240, 1754); g.globalCompositeOperation = "multiply";
    const k = 1240 / img.width, up = (x) => 26 * Math.sin(x / 170);
    for (let x = 0; x < 1240; x++) g.drawImage(img, x / k, 0, 1 / k, img.height, x, up(x), 1, img.height * k);
    for (const [y, h, l] of [[0, 560, "#f6f2ea"], [560, 620, "#9a8f80"], [1180, 574, "#d8cfc0"]]) {
      g.fillStyle = l; g.beginPath(); g.moveTo(0, y); g.lineTo(1240, y + 40 * (y > 0)); g.lineTo(1240, y + h + 40); g.lineTo(0, y + h); g.fill();
    }
    return c.toDataURL("image/jpeg", 0.85);
  }, "data:image/png;base64," + require("fs").readFileSync(`${fx}/rechnung_stadtwerke.png`).toString("base64"))).split(",")[1], "base64");
  await p.goto(base + "/upload"); await p.setInputFiles("input[type=file]", { name: "gefaltet.jpg", mimeType: "image/jpeg", buffer: waves });
  await p.click(".uploads a:has-text('open document')", { timeout: 120000 }); await p.waitForSelector(".detail .preview :is(iframe, img)"); const bid = docId();
  await p.click("summary:has-text('File tools')"); await openLooks();
  check("creases stay unless somebody ticks it", !(await p.isChecked(".modal label:has-text('Smooth out creases') input")));
  const flatter = p.waitForResponse((r) => /look=bw&smooth=1/.test(r.url())); await p.check(".modal label:has-text('Smooth out creases') input");
  check("the preview shows the page without its creases", (await flatter).ok());
  await p.waitForSelector(".looks .large img[src*='smooth=1']"); await p.waitForTimeout(500); await p.screenshot({ path: `${shots}/smooth.png` });
  await p.click(".looks .choice label:has-text('Colour')"); await p.waitForSelector(".looks .large img[alt*='colour']"); await p.screenshot({ path: `${shots}/smooth-colour.png` });
  was = await modified(bid); await p.click(".modal button.primary:has-text('Apply')"); await cleaned(bid, was);
  const flat = await (await ctx.request.get(`${base}/api/documents/${bid}/`)).json();
  check("the folded letter is flat, white and read", (await lookState(bid)) === "1:color+smooth" && (await white(bid)) > 0.8 && /Stadtwerke/.test(flat.content), `${await lookState(bid)} ${await white(bid)}`);
  await openLooks(); check("what was chosen is remembered", await p.isChecked(".modal label:has-text('Smooth out creases') input")); await p.keyboard.press("Escape");
  was = await modified(bid); await p.click("button:has-text('Undo clean-up')"); await cleaned(bid, was);
  check("smoothing can be undone", (await lookState(bid)) === "" && (await white(bid)) < 0.3, `${await white(bid)}`);

  await p.goto(`${base}/settings/security`); await p.waitForSelector("code.key"); const code = await p.locator("code.key").innerText();
  await p.locator("code.key").scrollIntoViewIfNeeded(); await p.screenshot({ path: `${shots}/server-key.png` });
  check("the server's key is shown for the app", /^([A-Z2-7]{4}-){4}[A-Z2-7]{4}$/.test(code), code);

  // ---- theme
  await p.click("button.themebtn"); await p.click("button.themebtn");
  check("dark theme applied and persisted", (await p.evaluate(() => document.documentElement.dataset.theme)) === "dark");
  await p.reload(); await p.waitForSelector("aside");
  check("theme survives reload without flash", (await p.evaluate(() => document.documentElement.dataset.theme)) === "dark");
  await p.screenshot({ path: `${shots}/dark.png` });

  // ---- settings: look, menu, list, server
  const prefs = async () => (await (await ctx.request.get(`${base}/api/ui_settings/`)).json()).settings;
  const kept = async (what, f) => { for (let i = 0; i < 30; i++) { if (f(await prefs())) return true; await p.waitForTimeout(100); } console.log(`      not kept: ${what}`); return false; };
  const root = (k) => p.evaluate((k) => document.documentElement.getAttribute(`data-${k}`), k);
  await p.goto(base + "/settings"); await p.click("[role=group][aria-label='Accent colour'] button[aria-label=Blue]"); await p.click("button:text-is('Large')"); await p.click("button:text-is('Compact')");
  await p.getByLabel("Dates").selectOption("iso");
  check("changes of the look show at once and are kept with the account", (await root("accent")) === "blue" && (await kept("look", (s) => s.whitepaper.appearance.density === "compact" && s.whitepaper.dateFormat === "iso")));
  // before any script of the page has run
  await p.route("**/assets/*.js", (r) => r.abort()); await p.goto(base + "/settings").catch(() => {});
  check("the look is there before the page is", (await root("accent")) === "blue" && (await root("size")) === "large" && (await root("theme")) === "dark");
  await p.unroute("**/assets/*.js"); await p.goto(base + "/settings/menu"); await p.uncheck("ul[aria-label=Add] label:has-text('Write') input"); await p.click("button[aria-label='Move Inbox up']");
  check("a menu entry is hidden, another one moved, and the focus moves along", (await p.locator("aside a:has-text('Write')").count()) === 0 && (await p.locator("aside nav a").nth(1).innerText()).startsWith("Inbox") && (await p.evaluate(() => document.activeElement.getAttribute("aria-label"))) === "Move Inbox up");
  await p.getByLabel("First page").selectOption("documents"); await kept("start", (s) => s.whitepaper.start === "documents"); await p.goto(base + "/");
  check("the chosen first page opens", await p.waitForSelector("h1:has-text('Documents')", { timeout: 5000 }).then(() => true, () => false));
  await p.goto(base + "/settings/list"); await p.check("label:text-is('Pages') input"); await p.uncheck("label:text-is('Preview') input"); await kept("columns", (s) => s.whitepaper.columns?.includes("pages") && !s.whitepaper.columns.includes("preview"));
  await p.goto(base + "/documents"); await p.waitForSelector("table.docs .c-title a"); const heads = (await p.locator("table.docs th").allInnerTexts()).map((x) => x.trim());
  check("the list has the chosen columns, and dates as chosen", heads.includes("Pages") && !(await p.locator("table.docs .thumb").count()) && /\d{4}-\d\d-\d\d/.test(await p.locator("table.docs td.c-created").first().innerText()), heads.join());
  await p.click("table.docs th button:has-text('Title')"); await p.waitForFunction(() => /ordering=title/.test(location.search)); await p.waitForSelector("th[aria-sort=ascending]"); await p.waitForTimeout(500);
  const titles = await p.locator("table.docs td.c-title a").allInnerTexts();
  check("a click on a heading sorts by it", titles.length > 1 && titles.join() === [...titles].sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase())).join(), titles.join());
  await p.click("button[aria-label=Cards]"); await p.waitForSelector(".tiles li"); await p.screenshot({ path: `${shots}/cards.png` });
  check("the same documents as cards", (await p.locator(".tiles li").count()) === titles.length); await kept("cards", (s) => s.whitepaper.listView === "cards");
  await p.click("button[aria-label=Table]"); await p.reload(); await p.waitForSelector("table.docs, .tiles");
  check("a change right before the page is loaded anew is kept", await kept("table", (s) => s.whitepaper.listView === "table"));
  await p.goto(base + "/settings/server"); await p.getByLabel("Name of this archive").fill("Familienarchiv"); await p.keyboard.press("Tab"); await p.waitForSelector("aside .brand:has-text('Familienarchiv')");
  await p.getByLabel("Delete for good after").fill("5"); await p.keyboard.press("Tab"); await kept("trash", (s) => s.trash_delay === 5); await p.goto(base + "/trash");
  check("settings of the server take effect at once", await p.waitForSelector("text=can be restored for 5 days", { timeout: 5000 }).then(() => true, () => false));
  await p.goto(base + "/settings/server"); await p.getByLabel("Template").fill("{{ created_year }}/{{ title }}"); const sample = await p.waitForSelector("text=The newest document would be", { timeout: 5000 }).then((e) => e.innerText(), () => "");
  check("a file name template shows what comes out of it", /\d{4}\/\S/.test(sample), sample);
  for (const [page, card] of [["appearance", "Colours"], ["appearance", "Layout"], ["appearance", "Date and time"], ["menu", "Entries"], ["menu", "Start page"], ["list", "Columns"]]) { await p.goto(`${base}/settings/${page}`); await p.click(`button[aria-label='Reset “${card}”']`); await p.waitForTimeout(250); }
  await p.goto(base + "/settings/server"); await p.click("button:has-text(\"Back to the server's own\")"); await p.getByLabel("Name of this archive").fill(""); await p.keyboard.press("Tab"); await p.waitForSelector("aside .brand:has-text('whitepaper')");
  check("Reset puts everything back", (await root("accent")) === null && (await p.locator("aside a:has-text('Write')").count()) === 1 && (await kept("reset", (s) => s.trash_delay === 30 && !s.whitepaper.columns && !s.whitepaper.start)));

  // ---- writing: memo, letter, notes; default labels; deadlines; emergency folder
  const send = (m, u, j) => p.evaluate(async ([m, u, j]) => { const r = await fetch(u, { method: m, headers: { "X-Requested-With": "whitepaper", "Content-Type": "application/json", Accept: "application/json; version=10" }, body: j && JSON.stringify(j) }); return r.json().catch(() => null); }, [m, u, j]);
  const filed = (n) => p.waitForFunction((n) => document.querySelectorAll(".uploads .st.success").length >= n, n, { timeout: 120000 });
  const folder = await send("POST", "/api/tags/", { name: "Notfall" });
  const due = await send("POST", "/api/custom_fields/", { name: "Fällig", data_type: "date" });
  await p.goto(base + "/settings/new"); await p.waitForSelector("text=New documents get");
  await p.locator(".about select").last().selectOption({ label: "Notfall" }); await p.waitForSelector(".picked .tag");
  await p.click(".settings nav a:has-text('Inbox and deadlines')"); await p.getByLabel("Custom field that says").selectOption({ label: "Fällig" }); await p.waitForTimeout(500);
  await p.goto(base + "/write"); await p.selectOption("[aria-label=Template]", "Checklist");
  await p.getByLabel("Title").fill("Einkaufszettel"); await p.locator("textarea").fill("## Größeres\n- [ ] Milch 😀\n- [x] Brot");
  await p.waitForSelector("text=cannot be printed"); await p.reload();
  check("draft of a memo survives a reload", (await p.getByLabel("Title").inputValue()) === "Einkaufszettel");
  await p.click("button:has-text('Save as PDF')"); await filed(1);
  await p.goto(base + "/write?kind=letter");
  await p.getByLabel("To", { exact: true }).fill("Stadtwerke\nHauptstr. 5\n1020 Wien"); await p.getByLabel("From", { exact: true }).fill("Eva Muster\n1010 Wien");
  await p.getByLabel("Subject").fill("Kündigung 4711"); await p.getByLabel("Text", { exact: true }).fill("Sehr geehrte Damen und Herren,\n\nhiermit kündige ich."); await p.reload();
  check("draft of a letter keeps the sender", (await p.getByLabel("From", { exact: true }).inputValue()).startsWith("Eva Muster"));
  await p.click("button:has-text('Save as PDF')"); await filed(1);
  await p.goto(base + "/write"); await p.setInputFiles("input[type=file]", [{ name: "k.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify({ title: "Aus Keep", listContent: [{ text: "Eier", isChecked: true }] })) }]); await filed(1);
  const tagged = (await send("GET", `/api/documents/?tags__id__all=${folder.id}&page_size=100`)).results;
  check("memo, letter and note are filed with the default tag", ["Einkaufszettel", "Kündigung 4711", "Aus Keep"].every((t) => tagged.some((d) => d.title === t)), tagged.map((d) => d.title).join(", "));
  check("their text can be searched", /kündige ich/.test(tagged.find((d) => d.title === "Kündigung 4711")?.content ?? ""));
  await send("PATCH", `/api/documents/${tagged[0].id}/`, { custom_fields: [{ field: due.id, value: new Date(Date.now() + 2 * 864e5).toISOString().slice(0, 10) }] });
  await p.goto(base + "/dashboard");
  check("deadline is on the dashboard", await p.waitForSelector(`section:has(h2:has-text('Deadlines')) a:has-text('${tagged[0].title}')`, { timeout: 10000 }).then(() => true, () => false));
  await p.goto(base + "/emergency"); await p.locator("main select").selectOption({ label: "Notfall" }); await p.waitForSelector(`text=${tagged.length} documents`);
  for (const b of ["Download ZIP", "Page to print"]) {
    const [d] = await Promise.all([p.waitForEvent("download"), p.click(`button:has-text('${b}')`)]);
    const head = require("fs").readFileSync(await d.path()).subarray(0, 4).toString("latin1");
    check(`emergency folder: ${b}`, head === (b === "Download ZIP" ? "PK\x03\x04" : "%PDF"), head);
  }

  // ---- many labels: found by typing, sorted by name and by use
  await p.evaluate(async () => { for (const name of ["Zoo", "Österreich", "Orange", ...Array.from({ length: 42 }, (_, i) => `Folder ${i + 1}`)]) await fetch("/api/tags/", { method: "POST", headers: { "Content-Type": "application/json", "X-Requested-With": "whitepaper" }, body: JSON.stringify({ name }) }); });
  await p.goto(base + "/manage/tags"); await p.waitForSelector("tbody td:has-text('Zoo')");
  const tagNames = async () => (await p.locator("tbody td:first-child").allInnerTexts()).map((x) => x.split("\n")[0].trim());
  const at = (l, x) => l.indexOf(x); let l = await tagNames();
  check("names are sorted like people do", at(l, "Folder 2") < at(l, "Folder 10") && at(l, "Orange") < at(l, "Österreich") && at(l, "Österreich") < at(l, "Zoo"), l.join());
  const uses = async () => (await p.locator("tbody td[data-label=Documents]").allInnerTexts()).map(Number);
  await p.click("th button:has-text('Documents')"); let u = await uses(); const most = u.every((x, i) => !i || u[i - 1] >= x);
  await p.click("th button:has-text('Documents')"); u = await uses();
  check("a list is sorted by its headings", most && u.every((x, i) => !i || u[i - 1] <= x) && (await p.getAttribute("th:has-text('Documents')", "aria-sort")) === "ascending");
  await p.goto(base + "/documents"); await p.click("table.docs .c-title a >> nth=0"); await p.waitForSelector("[aria-label='Find a tag']");
  await p.fill("[aria-label='Find a tag']", "osterr"); await p.keyboard.press("Enter");
  check("a tag is found by typing", (await p.locator("[aria-label='Chosen tags'] >> text=Österreich").count()) === 1);
  await p.click("form .savebar button:has-text('Save') >> nth=0"); await p.waitForSelector(".toast"); check("and saved", /Saved/.test(await toastText()));

  // ---- security: password change, 2FA, sessions
  await p.goto(base + "/settings/security"); await p.waitForSelector("text=Active sessions");
  const newPass = pass + "-changed";
  await p.fill("input[autocomplete=current-password]", "wrong"); await p.locator("input[autocomplete=new-password]").nth(0).fill(newPass); await p.locator("input[autocomplete=new-password]").nth(1).fill(newPass);
  await p.click("button:has-text('Change password')"); await p.waitForSelector(".toast.err");
  check("password change needs the current password", /Current password is incorrect/.test(await toastText()));
  await p.click("button:has-text('Set up two-factor')"); await p.waitForSelector(".qr svg");
  const secret = await p.textContent("code");
  await p.fill("input[autocomplete=one-time-code]", totp(secret)); await p.click("button:has-text('Turn on')"); await p.waitForSelector(".codes");
  const codes = await p.$$eval(".codes li", (l) => l.map((x) => x.textContent));
  check("2FA enrolled, ten recovery codes shown", codes.length === 10);
  await p.click("button:has-text('I saved them')"); await p.waitForSelector(".badge.ok:has-text('on')");
  await p.click("button:has-text('Sign out')"); await p.waitForSelector("input[name=u]");
  await login(user, pass); await p.waitForSelector("input[name=c]");
  check("sign-in asks for the authentication code", true);
  await p.fill("input[name=c]", codes[0]); await p.click("button.primary"); await p.waitForSelector("text=Dashboard");
  check("recovery code signs in", true);

  // ---- phones, which cannot show a PDF inside a page
  const phone = await browser.newContext({ storageState: await ctx.storageState(), viewport: { width: 390, height: 780 }, hasTouch: true, isMobile: true });
  const pp = await phone.newPage(); pp.on("pageerror", (e) => errors.push("phone: " + e.message));
  const twoPages = (await (await ctx.request.get(base + "/api/documents/?page_size=100&fields=id,page_count")).json()).results.find((d) => d.page_count > 1);
  await pp.goto(`${base}/documents/${twoPages.id}`); await pp.click("button:has-text('Preview')"); await pp.waitForSelector(".pages img");
  await pp.waitForFunction(() => document.querySelector(".pages img").naturalWidth > 1000, null, { timeout: 15000 });
  check("a phone shows the pages as pictures", (await pp.locator(".pages img").count()) === twoPages.page_count && !(await pp.locator("iframe").count()) && (await pp.evaluate(() => document.documentElement.scrollWidth <= innerWidth)));
  await pp.screenshot({ path: `${shots}/pages-phone.png` }); await phone.close();

  // ---- backup: a passphrase with a slip would show when it is too late
  await p.goto(base + "/backup/settings"); const secret2 = p.locator("input[type=password]").first();
  await secret2.fill("correct horse"); await p.fill("[aria-label='Passphrase again']", "correct hrose"); await p.click("button:has-text('Save settings')"); await p.waitForSelector(".toast.err:has-text('not the same')");
  await p.fill("[aria-label='Passphrase again']", "correct horse"); await p.click("button:has-text('Save settings')"); await p.waitForSelector("text=Backup settings saved");
  check("the passphrase of backups has to be the same twice", true);
  await p.goto(base + "/backup"); await p.click("button:has-text('Local only')"); await p.waitForSelector("a[download$='.age']", { timeout: 30000 }); await p.waitForSelector(".badge:has-text('verified')", { timeout: 30000 });
  const [saved] = await Promise.all([p.waitForEvent("download"), p.click("a[download$='.age']")]);
  check("an encrypted backup is made and saved by the browser itself", require("fs").statSync(await saved.path()).size > 1000);

  // ---- a letter that was begun is nothing for the next one at this computer
  await p.goto(base + "/write"); await p.fill("textarea", "Only for me"); answer = false; await p.click("button:has-text('Sign out')");
  check("signing out asks before it deletes a draft", (await p.locator("textarea").inputValue()) === "Only for me"); answer = true;
  await p.click("button:has-text('Sign out')"); await p.waitForSelector("input[name=u]");
  check("no draft is left in the browser", !(await p.evaluate(() => JSON.stringify(localStorage))).includes("Only for me"));
  await login(user, pass); await p.waitForSelector("input[name=c]"); await p.fill("input[name=c]", codes[1]); await p.click("button.primary"); await p.waitForSelector("text=Dashboard");

  // ---- admin: create a limited user and sign in as them
  await p.goto(base + "/admin"); await p.click("button:has-text('New group')"); await p.fill(".modal input[type=text]", "Buchhaltung");
  await p.check(".modal input[aria-label='view Tasks']"); await p.click(".modal button.primary"); await p.waitForSelector("tr:has-text('Buchhaltung')");
  await p.click("tr:has-text('Buchhaltung') button:has-text('Edit')"); await p.waitForSelector(".modal");
  check("group created with its permissions", (await p.isChecked(".modal input[aria-label='view Tasks']")) && !(await p.isChecked(".modal input[aria-label='delete Tasks']")));
  await p.click(".modal button:has-text('Cancel')"); await p.click("tr:has-text('Buchhaltung') button:has-text('Delete')"); await p.waitForSelector("td:has-text('No groups')");
  check("group deleted", true);
  await p.click("button:has-text('New user')");
  await p.fill(".modal input:not([type=password]):not([type=checkbox])", "erika"); await p.fill(".modal input[type=password]", "Erika-Passwort-1");
  await p.selectOption(".modal select", { label: "Read only" }); await p.click(".modal button.primary"); await p.waitForSelector("td:has-text('erika')");
  await p.click("button:has-text('Sign out')"); await p.waitForSelector("input[name=u]");
  await login("erika", "Erika-Passwort-1"); await p.waitForSelector("text=Dashboard");
  await p.goto(base + "/documents"); await p.waitForSelector("h1:has-text('Documents')");
  check("read-only user sees no upload/users entries", (await p.locator("aside nav a:has-text('Upload')").count()) === 0 && (await p.locator("aside nav a[href='/admin']").count()) === 0);

  check("no uncaught JavaScript errors", errors.length === 0, errors.join("; "));
  console.log(`\n${passed} passed, ${failed} failed  (screenshots in ${shots})`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error("E2E crashed:", e.message.split("\n")[0]); process.exit(2); });
