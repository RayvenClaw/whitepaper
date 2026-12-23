// The labels a new document gets, wherever it comes from.
import { useState } from "preact/hooks";
import type { Entity } from "./api";
import { tagColors } from "./colors";
import { FEW, shortlist } from "./names";
import { type About, type Look, sorted } from "./prefs";
import { correspondents, docTypes, tags } from "./session";

export function AboutFields({
  about,
  onChange,
  withDate = true,
}: {
  about: About;
  onChange: (a: About) => void;
  withDate?: boolean;
}) {
  const one = (label: string, list: Entity[], value: number | null, on: (v: number | null) => void) => (
    <label>
      {label}
      <select value={value ?? ""} onChange={(e) => on(Number(e.currentTarget.value) || null)}>
        <option value="">—</option>
        {sorted(list).map((x) => (
          <option key={x.id} value={x.id}>
            {x.name}
          </option>
        ))}
      </select>
    </label>
  );
  return (
    <div class="about">
      {withDate && (
        <label>
          Date
          <input
            type="date"
            value={about.created}
            title="Empty: the date found in the text"
            onInput={(e) => onChange({ ...about, created: e.currentTarget.value })}
          />
        </label>
      )}
      {one("Correspondent", correspondents.value, about.correspondent, (correspondent) =>
        onChange({ ...about, correspondent }),
      )}
      {one("Document type", docTypes.value, about.document_type, (document_type) =>
        onChange({ ...about, document_type }),
      )}
      <TagField value={about.tags} onChange={(t) => onChange({ ...about, tags: t })} />
    </div>
  );
}

export function TagField({
  value,
  label = "Tags",
  disabled,
  onChange,
}: {
  value: number[];
  label?: string;
  disabled?: boolean;
  onChange: (t: number[]) => void;
}) {
  return (
    <label>
      {label}
      <select
        value=""
        disabled={disabled}
        onChange={(e) => {
          const id = Number(e.currentTarget.value);
          e.currentTarget.value = "";
          if (id) onChange([...value, id]);
        }}
      >
        <option value="">Add a tag…</option>
        {sorted(tags.value)
          .filter((t) => !value.includes(t.id))
          .map((t) => (
            <option key={t.id} value={t.id}>
              {t.name}
            </option>
          ))}
      </select>
      {value.length > 0 && (
        <span class="picked">
          {value.map((id) => {
            const t = tags.value.find((x) => x.id === id);
            return (
              <button
                type="button"
                key={id}
                class="tag"
                disabled={disabled}
                style={tagColors(t)}
                aria-label={`Remove tag ${t?.name ?? id}`}
                onClick={(e) => {
                  // inside a label a click would also open the list
                  e.preventDefault();
                  onChange(value.filter((x) => x !== id));
                }}
              >
                {t?.name ?? `#${id}`} {!disabled && "×"}
              </button>
            );
          })}
        </span>
      )}
    </label>
  );
}

/** All tags to click on. When there are many, the chosen ones come first and a field finds the others. */
export function TagChips({
  value,
  disabled,
  onChange,
}: {
  value: number[];
  disabled?: boolean;
  onChange: (t: number[]) => void;
}) {
  const [find, setFind] = useState("");
  const [all, setAll] = useState(false);
  const list = sorted(tags.value);
  const chip = (t: Entity) => {
    const on = value.includes(t.id);
    return (
      <button
        type="button"
        key={t.id}
        class={`chip${on ? " on" : ""}`}
        aria-pressed={on}
        disabled={disabled}
        style={on ? tagColors(t) : undefined}
        onClick={() => onChange(on ? value.filter((x) => x !== t.id) : [...value, t.id])}
      >
        {t.name}
      </button>
    );
  };
  if (list.length <= FEW) return <div class="chips">{list.map(chip)}</div>;
  const chosen = list.filter((t) => value.includes(t.id));
  const others = list.filter((t) => !value.includes(t.id));
  const { shown, more } = shortlist(others, find, all ? others.length : FEW);
  return (
    <>
      <div class="chips" role="group" aria-label="Chosen tags">
        {chosen.map(chip)}
        {!chosen.length && <span class="muted">None chosen</span>}
      </div>
      {!disabled && (
        <>
          <input
            type="search"
            class="find"
            placeholder={`Find one of ${list.length} tags…`}
            aria-label="Find a tag"
            value={find}
            onInput={(e) => setFind(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key !== "Enter") return;
              // Enter takes the first one found; it must not save the document
              e.preventDefault();
              if (!find.trim() || !shown.length) return;
              onChange([...value, shown[0].id]);
              setFind("");
            }}
          />
          <div class="chips" role="group" aria-label="Other tags">
            {shown.map(chip)}
            {more > 0 && (
              <button type="button" class="chip more-chip" onClick={() => setAll(true)}>
                {more} more…
              </button>
            )}
            {!shown.length && <span class="muted">No other tag is called that.</span>}
          </div>
        </>
      )}
    </>
  );
}

/** How memos and letters look. */
export function LookFields({ look, onChange }: { look: Look; onChange: (l: Look) => void }) {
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
