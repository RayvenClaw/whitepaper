// Settings of the server itself, for administrators: `/api/config/`, which goes before the PAPERLESS_* environment.
import { useEffect, useLayoutEffect, useState } from "preact/hooks";
import { api, type Doc, type Page } from "../../api";
import { me } from "../../session";
import { attempt, Link, toast } from "../../ui";
import { Card, Entry, Pick, Row, Rows, Switch } from "./parts";

interface Choices {
  mode: string;
  language: string;
  filename_format: string | null;
  empty_trash_delay: number;
  consumer_recursive: boolean;
  consumer_subdirs_as_tags: boolean;
}
interface Config extends Record<keyof Choices, unknown> {
  app_title: string | null;
  environment: Choices & { consumption_dir: string };
  /** What Tesseract can read; null: it is not there. */
  ocr_languages: string[] | null;
}

const MODES: [string, string][] = [
  ["skip", "Only files without any text"],
  ["redo", "Also files where some pages have none"],
  ["force", "Always, also files that have their text"],
  ["off", "Never"],
];
const EXAMPLES = [
  "{{ created_year }}/{{ correspondent }}/{{ title }}",
  "{{ document_type }}/{{ created }} {{ title }}",
];

/** "deu" → "German". */
const language = (code: string) => {
  try {
    return new Intl.DisplayNames(["en"], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
};

export function ServerPage() {
  const [c, setC] = useState<Config>();
  useEffect(() => {
    void attempt(async () => setC(await api<Config>("/api/config/1/")));
  }, []);
  if (!c) return <p class="muted">Loading…</p>;
  const env = c.environment;
  const save = (patch: Partial<Record<keyof Config, unknown>>) =>
    attempt(async () => {
      const now = await api<Config>("/api/config/1/", { method: "PATCH", json: patch });
      setC(now);
      if (me.value)
        me.value = {
          ...me.value,
          settings: {
            ...me.value.settings,
            app_title: now.app_title,
            trash_delay: now.empty_trash_delay ?? env.empty_trash_delay,
          },
        };
      toast("Saved");
    });
  /** Whether it is set here; other clients may have stored an empty text. */
  const isSet = (k: keyof Choices) => c[k] != null && c[k] !== "";
  const value = <K extends keyof Choices>(k: K) => (isSet(k) ? c[k] : env[k]) as Choices[K];
  // what other clients call it
  const mode = MODES.some(([k]) => k === value("mode")) ? value("mode") : "skip";
  /** The way back to what the server was started with. */
  const back = (k: keyof Choices) =>
    isSet(k) && (
      <button type="button" class="quiet" onClick={() => save({ [k]: null })}>
        Back to the server's own
      </button>
    );
  const chosen = value("language").split("+").filter(Boolean);
  const installed = c.ocr_languages ?? [];
  return (
    <>
      <p class="muted">
        For everybody who uses this server, at once and without a restart. What you set here goes before the environment
        variables it was started with.
      </p>
      <Card title="Name">
        <Row label="Name of this archive" hint="In the menu and in the title of the browser.">
          <Entry
            maxLength={48}
            placeholder="whitepaper"
            value={c.app_title ?? ""}
            onSave={(v) => save({ app_title: v || null })}
          />
        </Row>
      </Card>
      <Card title="Reading text (OCR)" hint="Applies to new documents, and to others when their text is read again.">
        {!c.ocr_languages && <p class="err">Tesseract is not installed on this server, so no text is read.</p>}
        <Pick label="Read" value={mode} options={MODES} onChange={(m) => save({ mode: m })} />
        {back("mode")}
        <Rows label="Languages" hint="Each one more makes reading slower, so choose only those your documents are in.">
          <span class="chips" role="group" aria-label="Languages">
            {[...new Set([...chosen, ...installed])].map((l) => {
              const on = chosen.includes(l);
              return (
                <button
                  key={l}
                  type="button"
                  class={`chip${on ? " on" : ""}`}
                  aria-pressed={on}
                  disabled={on && chosen.length === 1}
                  onClick={() => save({ language: (on ? chosen.filter((x) => x !== l) : [...chosen, l]).join("+") })}
                >
                  {language(l)}
                </button>
              );
            })}
          </span>
        </Rows>
        {back("language")}
      </Card>
      <FileNames value={value("filename_format") ?? ""} onSave={(v) => save({ filename_format: v || null })} />
      <Card title="Watched folder" hint={<code>{env.consumption_dir}</code>}>
        <Switch
          label="Look into folders inside it as well"
          on={value("consumer_recursive")}
          onChange={(consumer_recursive) => save({ consumer_recursive })}
        />
        <Switch
          label="Folders become tags"
          hint="A file in “house/tax” gets the tags “house” and “tax”."
          on={value("consumer_subdirs_as_tags")}
          disabled={!value("consumer_recursive")}
          onChange={(consumer_subdirs_as_tags) => save({ consumer_subdirs_as_tags })}
        />
      </Card>
      <Card title="Trash">
        <Row label="Delete for good after" hint="Days from when a document was moved to the trash.">
          <Entry
            number
            min={1}
            max={36500}
            value={String(value("empty_trash_delay"))}
            onSave={(v) => save({ empty_trash_delay: Number(v) })}
          />
        </Row>
        {back("empty_trash_delay")}
      </Card>
      <p class="muted">
        More for administrators: <Link href="/admin">users and groups</Link>, <Link href="/backup">backup</Link>,{" "}
        <Link href="/status">state of the system</Link>.
      </p>
    </>
  );
}

function FileNames({ value, onSave }: { value: string; onSave: (v: string) => void }) {
  const [text, setText] = useState(value);
  const [example, setExample] = useState("");
  useLayoutEffect(() => setText(value), [value]);
  // what the newest document would be called
  useEffect(() => {
    if (!text.trim()) return setExample("");
    let on = true;
    const t = setTimeout(async () => {
      try {
        const d = (await api<Page<Doc>>("/api/documents/?ordering=-added&page_size=1&fields=id")).results[0];
        if (!d) return;
        const name = await api<string>("/api/storage_paths/test/", {
          method: "POST",
          json: { path: text, document: d.id },
        });
        if (on) setExample(name);
      } catch {
        if (on) setExample("");
      }
    }, 400);
    return () => {
      on = false;
      clearTimeout(t);
    };
  }, [text]);
  return (
    <Card
      title="File names"
      hint="How files are named and sorted into folders on the server. Empty: by number. Documents there already are renamed when they are changed next; a storage path goes before this."
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          onSave(text.trim());
        }}
      >
        <label>
          Template
          <span class="row">
            <input
              value={text}
              maxLength={500}
              spellcheck={false}
              placeholder="0000123"
              onInput={(e) => setText(e.currentTarget.value)}
            />
            <button class="primary" disabled={text.trim() === value}>
              Save
            </button>
          </span>
        </label>
      </form>
      {example && (
        <p class="muted">
          The newest document would be <code>{example}</code>
        </p>
      )}
      <div class="chips">
        <span class="muted">Examples</span>
        {EXAMPLES.map((x) => (
          <button key={x} type="button" class="chip" onClick={() => setText(x)}>
            {x}
          </button>
        ))}
      </div>
    </Card>
  );
}
