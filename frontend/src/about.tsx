// The labels a new document gets, wherever it comes from.
import type { Entity } from "./api";
import { type About, sorted } from "./prefs";
import { correspondents, docTypes, tags } from "./session";

const tagStyle = (t?: Entity) => ({ background: t?.color, color: t?.text_color });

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

export function TagField({ value, onChange }: { value: number[]; onChange: (t: number[]) => void }) {
  return (
    <label>
      Tags
      <select
        value=""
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
                style={tagStyle(t)}
                aria-label={`Remove tag ${t?.name ?? id}`}
                onClick={(e) => {
                  // inside a label a click would also open the list
                  e.preventDefault();
                  onChange(value.filter((x) => x !== id));
                }}
              >
                {t?.name ?? `#${id}`} ×
              </button>
            );
          })}
        </span>
      )}
    </label>
  );
}
