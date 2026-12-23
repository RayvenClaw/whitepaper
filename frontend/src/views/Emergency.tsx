// The documents relatives need if something happens: marked with a tag, handed out as ZIP and a list to print.
import { useEffect, useState } from "preact/hooks";
import { api, type Doc, download, type Page, qs, saveBlob } from "../api";
import { longDate, makePdf } from "../notes";
import { prefs, setPrefs, sorted } from "../prefs";
import { correspondents, nameOf, tags } from "../session";
import { attempt, fmtDate, Head, Link } from "../ui";

export default function Emergency() {
  const p = prefs();
  const [docs, setDocs] = useState<Doc[]>();
  const [note, setNote] = useState(p.emergencyNote);
  const [busy, setBusy] = useState(false);
  const tag = p.emergencyTag;
  useEffect(() => {
    setDocs(undefined);
    if (!tag) return;
    let on = true;
    void attempt(async () => {
      const query = {
        tags__id__all: tag,
        ordering: "title",
        page_size: 100000,
        fields: "id,title,created,correspondent",
      };
      const r = await api<Page<Doc>>(`/api/documents/?${qs(query)}`);
      if (on) setDocs(r.results);
    });
    return () => {
      on = false;
    };
  }, [tag]);
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true);
    await attempt(f);
    setBusy(false);
  };
  const zip = () =>
    download("/api/documents/bulk_download/", "Emergency folder.zip", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ documents: docs?.map((d) => d.id), content: "archive", compression: "none" }),
    });
  const list = async () => {
    const rows = docs?.map((d) => {
      const more = [
        longDate(new Date(`${d.created.slice(0, 10)}T12:00`)),
        nameOf(correspondents.value, d.correspondent),
      ]
        .filter(Boolean)
        .join(" · ");
      return `- **${d.title.replaceAll("**", "* *")}**\n    ${more}\n`;
    });
    const text = `${note.trim() ? `${note.trim()}\n\n` : ""}## Documents\n${rows?.join("")}`;
    const memo = { title: "Emergency folder", line: `As of ${longDate()}`, text, look: p.look };
    saveBlob(await makePdf("memo", memo), "Emergency folder - read this first.pdf");
  };
  return (
    <>
      <Head title="Emergency folder" />
      <p class="muted">
        The documents your relatives need if something happens to you: as a ZIP file for a USB stick, with a page to
        print that lists them and says what you write here.
      </p>
      <section class="card narrow">
        <label>
          Tag of these documents
          <select
            value={tag ?? ""}
            onChange={(e) => {
              const emergencyTag = Number(e.currentTarget.value) || null;
              void attempt(() => setPrefs({ emergencyTag }));
            }}
          >
            <option value="">Choose a tag…</option>
            {sorted(tags.value).map((t) => (
              <option key={t.id} value={t.id}>
                {t.name}
              </option>
            ))}
          </select>
        </label>
        <label>
          For your relatives
          <textarea
            rows={6}
            placeholder="Whom to call, where the keys are, which insurance to tell"
            value={note}
            onInput={(e) => setNote(e.currentTarget.value)}
            onBlur={() => note !== p.emergencyNote && attempt(() => setPrefs({ emergencyNote: note }))}
          />
        </label>
        <div class="row">
          <button class="primary" disabled={busy || !docs?.length} onClick={() => run(zip)}>
            Download ZIP
          </button>
          <button disabled={busy || !docs?.length} onClick={() => run(list)}>
            Page to print
          </button>
        </div>
        <p class="muted">
          Neither is encrypted, so that anybody can open them. Keep them where only the right people look.
        </p>
      </section>
      {docs && (
        <section class="part">
          <header>
            <h2>{docs.length === 1 ? "1 document" : `${docs.length} documents`}</h2>
          </header>
          <ul class="lines card">
            {docs.map((d) => (
              <li key={d.id}>
                <span>
                  <Link href={`/documents/${d.id}`}>{d.title}</Link>
                </span>
                <span class="muted">{fmtDate(d.created)}</span>
              </li>
            ))}
            {!docs.length && <li class="muted">No document has this tag yet.</li>}
          </ul>
        </section>
      )}
    </>
  );
}
