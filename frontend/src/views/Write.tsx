// Memos and letters: written here, made into a PDF by the server, filed like any other document.
import { useEffect, useRef, useState } from "preact/hooks";
import { AboutFields } from "../about";
import { isoDay, type Letter, longDate, lost, type Memo, makePdf, pdfName, readNote } from "../notes";
import { type About, type Look, prefs, setPrefs, type Template } from "../prefs";
import { navigate, params, path } from "../router";
import { attempt, errMsg, Modal, toast } from "../ui";
import { upload } from "../uploads";

type Kind = "memo" | "letter";
interface Draft {
  title: string;
  text: string;
  recipient: string;
  placeDate: string;
  /** Undefined until changed: then that of the last letter. */
  sender?: string;
  contact?: string;
}
const EMPTY: Draft = { title: "", text: "", recipient: "", placeDate: "" };
const key = (k: Kind) => `whitepaper-draft-${k}`;
const readDraft = (k: Kind): Draft => {
  try {
    return { ...EMPTY, ...(JSON.parse(localStorage.getItem(key(k)) ?? "{}") as Partial<Draft>) };
  } catch {
    return EMPTY;
  }
};
const keepDraft = (k: Kind, d: Draft | null) => {
  try {
    if (d) localStorage.setItem(key(k), JSON.stringify(d));
    else localStorage.removeItem(key(k));
  } catch {
    // without storage a draft lasts as long as the page
  }
};

export default function Write() {
  const kind: Kind = params(path.value).get("kind") === "letter" ? "letter" : "memo";
  return (
    <>
      <h1>Write</h1>
      <div class="tabs" role="tablist">
        {(["memo", "letter"] as const).map((k) => (
          <button
            key={k}
            role="tab"
            aria-selected={kind === k}
            class={kind === k ? "on" : ""}
            onClick={() => navigate(`/write?kind=${k}`)}
          >
            {k === "memo" ? "Memo" : "Letter"}
          </button>
        ))}
      </div>
      <Editor key={kind} kind={kind} />
    </>
  );
}

function Editor({ kind }: { kind: Kind }) {
  const p = prefs();
  const letter = kind === "letter";
  const [d, setD] = useState(() => readDraft(kind));
  const sender = d.sender ?? p.sender;
  const contact = d.contact ?? p.senderContact;
  const [look, setLook] = useState<Look>(p.look);
  const [about, setAbout] = useState<About>({ ...p.upload, created: isoDay() });
  const [preview, setPreview] = useState("");
  const [missing, setMissing] = useState("");
  const [busy, setBusy] = useState(false);
  const notes = useRef<HTMLInputElement>(null);
  const placeDate = d.placeDate || (p.place ? `${p.place}, ${longDate()}` : longDate());
  const change = (patch: Partial<Draft>) => {
    const next = { ...d, ...patch };
    setD(next);
    keepDraft(kind, next);
  };

  // what the PDF's fonts lack, once the typing pauses
  const all = letter ? [d.title, d.text, d.recipient, sender, contact, placeDate].join("\n") : `${d.title}\n${d.text}`;
  useEffect(() => {
    if (/^\p{ASCII}*$/u.test(all)) return setMissing("");
    let on = true;
    const t = setTimeout(() => {
      lost(all)
        .then((l) => on && setMissing(l))
        .catch(() => {});
    }, 500);
    return () => {
      on = false;
      clearTimeout(t);
    };
  }, [all]);
  useEffect(() => () => URL.revokeObjectURL(preview), [preview]);

  const what = (): Memo | Letter =>
    letter
      ? { sender, contact, recipient: d.recipient, place_date: placeDate, subject: d.title.trim(), text: d.text, look }
      : { title: d.title.trim(), line: longDate(), text: d.text, look };
  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    try {
      await f();
    } catch (e) {
      toast(errMsg(e), true);
    } finally {
      setBusy(false);
    }
  };
  const show = () => run(async () => setPreview(URL.createObjectURL(await makePdf(kind, what()))));
  const save = () =>
    run(async () => {
      const pdf = await makePdf(kind, what());
      if (letter)
        void setPrefs({ sender, senderContact: contact, place: placeDate.split(",").slice(0, -1).join(",").trim() });
      const fallback = letter ? "Letter" : "Memo";
      const file = new File([pdf], pdfName(d.title, fallback), { type: "application/pdf" });
      // the text stays here if the server did not get it
      if (!(await upload([file], about, d.title.trim() || fallback))) {
        toast("It was not uploaded. Your text is still here; try again.", true);
        return;
      }
      keepDraft(kind, null);
      navigate("/upload");
    });
  const importNotes = (files: File[]) =>
    run(async () => {
      let n = 0;
      for (const f of files) {
        try {
          const note = readNote(f.name, await f.text());
          if (!note) continue;
          const memo: Memo = {
            title: note.title,
            line: note.day && longDate(new Date(`${note.day}T12:00`)),
            text: note.text,
            look,
          };
          const file = new File([await makePdf("memo", memo)], pdfName(note.title, "Memo"), {
            type: "application/pdf",
          });
          if (await upload([file], { ...prefs().upload, created: note.day }, note.title)) n++;
        } catch (e) {
          toast(`${f.name}: ${errMsg(e)}`, true);
        }
      }
      toast(`${n} ${n === 1 ? "note" : "notes"} imported`);
      if (n) navigate("/upload");
    });

  return (
    <div class="write">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <Templates kind={kind} title={d.title} text={d.text} onUse={(title, text) => change({ title, text })} />
        {letter && (
          <>
            <div class="two">
              <label>
                To
                <textarea
                  rows={4}
                  required
                  placeholder={"Name\nStreet\nTown"}
                  value={d.recipient}
                  onInput={(e) => change({ recipient: e.currentTarget.value })}
                />
              </label>
              <label>
                From
                <textarea
                  rows={4}
                  placeholder="Your name and address"
                  value={sender}
                  onInput={(e) => change({ sender: e.currentTarget.value })}
                />
              </label>
            </div>
            <Addresses value={d.recipient} onUse={(recipient) => change({ recipient })} />
            <div class="two">
              <label>
                Place and date
                <input value={placeDate} onInput={(e) => change({ placeDate: e.currentTarget.value })} />
              </label>
              <label>
                Phone, e-mail
                <textarea rows={1} value={contact} onInput={(e) => change({ contact: e.currentTarget.value })} />
              </label>
            </div>
          </>
        )}
        <label>
          {letter ? "Subject" : "Title"}
          <input maxLength={128} value={d.title} onInput={(e) => change({ title: e.currentTarget.value })} />
        </label>
        <label>
          Text
          <textarea rows={14} required value={d.text} onInput={(e) => change({ text: e.currentTarget.value })} />
        </label>
        <p class="muted">
          <code># Heading</code> <code>- list</code> <code>- [ ] box to tick</code> <code>**bold**</code>{" "}
          <code>--- line</code>
        </p>
        {missing && (
          <p class="err" role="alert">
            These characters cannot be printed and become “?”: {missing}
          </p>
        )}
        <details class="details">
          <summary>Labels, font and paper</summary>
          <AboutFields about={about} onChange={setAbout} />
          <LookFields
            look={look}
            onChange={(l) => {
              setLook(l);
              void attempt(() => setPrefs({ look: l }));
            }}
          />
        </details>
        <div class="row">
          <button class="primary" disabled={busy}>
            Save as PDF
          </button>
          <button type="button" disabled={busy} onClick={show}>
            Preview
          </button>
          <button
            type="button"
            disabled={busy || !(d.title || d.text)}
            onClick={() => {
              if (!confirm("Discard this text?")) return;
              keepDraft(kind, null);
              setD(EMPTY);
            }}
          >
            Discard
          </button>
          {!letter && (
            <button
              type="button"
              disabled={busy}
              title="Markdown, text files or a Google Keep export (Takeout, JSON)"
              onClick={() => notes.current?.click()}
            >
              Import notes…
            </button>
          )}
          <input
            ref={notes}
            type="file"
            multiple
            hidden
            accept=".md,.markdown,.txt,.json"
            onChange={(e) => {
              const list = [...(e.currentTarget.files ?? [])];
              e.currentTarget.value = "";
              if (list.length) void importNotes(list);
            }}
          />
        </div>
      </form>
      {preview && <iframe class="paper" src={preview} title="Preview" />}
    </div>
  );
}

function LookFields({ look, onChange }: { look: Look; onChange: (l: Look) => void }) {
  return (
    <div class="about">
      <label>
        Font
        <select value={look.font} onChange={(e) => onChange({ ...look, font: e.currentTarget.value as Look["font"] })}>
          <option value="sans">Sans</option>
          <option value="serif">Serif</option>
          <option value="mono">Monospace</option>
        </select>
      </label>
      <label>
        Size
        <select value={look.size} onChange={(e) => onChange({ ...look, size: Number(e.currentTarget.value) })}>
          {[9, 10, 11, 12, 13, 14, 16].map((n) => (
            <option key={n} value={n}>
              {n} pt
            </option>
          ))}
        </select>
      </label>
      <label>
        Paper
        <select
          value={look.us_letter ? "letter" : "a4"}
          onChange={(e) => onChange({ ...look, us_letter: e.currentTarget.value === "letter" })}
        >
          <option value="a4">A4</option>
          <option value="letter">US Letter</option>
        </select>
      </label>
    </div>
  );
}

function Templates({
  kind,
  title,
  text,
  onUse,
}: {
  kind: Kind;
  title: string;
  text: string;
  onUse: (title: string, text: string) => void;
}) {
  const [chosen, setChosen] = useState("");
  const field = kind === "letter" ? "letterTemplates" : "memoTemplates";
  const list = prefs()[field];
  const store = (l: Template[]) => attempt(() => setPrefs({ [field]: l }));
  const use = (name: string) => {
    setChosen(name);
    const t = list.find((x) => x.name === name);
    if (!t || (text.trim() && !confirm("Replace what you wrote?"))) return;
    const today = longDate();
    onUse(t.title.replaceAll("{date}", today), t.text.replaceAll("{date}", today));
  };
  const save = () => {
    const name = prompt("Name of the template. One of the same name is replaced.", chosen)?.trim();
    if (!name) return;
    const t = { name, title, text };
    void store(list.some((x) => x.name === name) ? list.map((x) => (x.name === name ? t : x)) : [...list, t]);
    setChosen(name);
  };
  return (
    <div class="row">
      <select aria-label="Template" value={chosen} onChange={(e) => use(e.currentTarget.value)}>
        <option value="">Start from a template…</option>
        {list.map((t) => (
          <option key={t.name} value={t.name}>
            {t.name}
          </option>
        ))}
      </select>
      <button type="button" disabled={!text.trim()} onClick={save}>
        Save as template
      </button>
      {chosen && (
        <button
          type="button"
          onClick={() => {
            if (!confirm(`Delete the template “${chosen}”?`)) return;
            void store(list.filter((t) => t.name !== chosen));
            setChosen("");
          }}
        >
          Delete template
        </button>
      )}
    </div>
  );
}

const nameIn = (address: string) => address.split("\n")[0].trim();

function Addresses({ value, onUse }: { value: string; onUse: (a: string) => void }) {
  const [open, setOpen] = useState(false);
  const list = prefs().contacts;
  const store = (l: string[]) =>
    attempt(() => setPrefs({ contacts: [...l].sort((a, b) => nameIn(a).localeCompare(nameIn(b))) }));
  const known = list.includes(value.trim());
  return (
    <div class="row">
      <button type="button" onClick={() => setOpen(true)}>
        Address book
      </button>
      <button type="button" disabled={!value.trim() || known} onClick={() => store([...list, value.trim()])}>
        {known ? "In the address book" : "Remember this address"}
      </button>
      {open && (
        <Modal title="Address book" onClose={() => setOpen(false)}>
          <ul class="addresses">
            {list.map((a) => (
              <li key={a}>
                <button
                  type="button"
                  onClick={() => {
                    onUse(a);
                    setOpen(false);
                  }}
                >
                  <b>{nameIn(a)}</b>
                  <small>{a.split("\n").slice(1).join(", ")}</small>
                </button>
                <button
                  type="button"
                  aria-label={`Delete ${nameIn(a)}`}
                  onClick={() => confirm(`Delete ${nameIn(a)}?`) && store(list.filter((x) => x !== a))}
                >
                  ×
                </button>
              </li>
            ))}
            {!list.length && <li class="muted">Nobody here yet. Fill in “To” and choose “Remember this address”.</li>}
          </ul>
          <button type="button" onClick={() => setOpen(false)}>
            Close
          </button>
        </Modal>
      )}
    </div>
  );
}
