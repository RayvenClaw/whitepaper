// The parts of the document filter beyond the plain search row: the "more" panel and the list of what is active.
import { useState } from "preact/hooks";
import type { Entity } from "./api";
import { CfInput, cfOps, describeCf } from "./cf";
import { sorted } from "./prefs";
import { describeRule, type Filters, formatExtra, NO_FILTERS, parseCf, parseExtra } from "./rules";
import { correspondents, customFields, docTypes, nameOf, storagePaths, tags } from "./session";
import { fmtDate } from "./ui";

type Change = (patch: Partial<Filters>) => void;
const LISTS: Record<string, { value: Entity[] }> = {
  tag: tags,
  correspondent: correspondents,
  type: docTypes,
  storage: storagePaths,
};
const split = (s: string) => s.split(",").filter(Boolean);
export const addId = (list: string, id: string) =>
  list === "none" || !list ? id : split(list).includes(id) ? list : `${list},${id}`;

export function MoreFilters({ f, set }: { f: Filters; set: Change }) {
  const now = parseCf(f.cf);
  const [field, setField] = useState(now?.[0] ?? 0);
  const [op, setOp] = useState(now ? (now[1] === "exists" && now[2] === false ? "missing" : now[1]) : "");
  const [value, setValue] = useState<unknown>(now?.[2] ?? null);
  const def = customFields.value.find((x) => x.id === field);
  const ops = cfOps(def?.data_type);
  const cur = ops.find(([o]) => o === op) ?? ops[0];
  const val = def?.data_type === "boolean" ? !!value : value;
  const apply = () => {
    if (cur[2] && (val === null || val === "")) return;
    set({ cf: JSON.stringify([field, cur[2] ? cur[0] : "exists", cur[2] ? val : cur[0] === "exists"]) });
  };
  return (
    <div class="more">
      <label>
        Created from
        <input type="date" value={f.from} onChange={(e) => set({ from: (e.target as HTMLInputElement).value })} />
      </label>
      <label>
        Created until
        <input type="date" value={f.to} onChange={(e) => set({ to: (e.target as HTMLInputElement).value })} />
      </label>
      <label>
        Without tag
        <select
          value=""
          onChange={(e) => {
            const el = e.target as HTMLSelectElement;
            if (el.value) set({ notag: addId(f.notag, el.value) });
            el.value = "";
          }}
        >
          <option value="">Choose…</option>
          {sorted(tags.value).map((t) => (
            <option key={t.id} value={t.id}>
              {t.name}
            </option>
          ))}
        </select>
      </label>
      {customFields.value.length > 0 && (
        <form
          class="row"
          aria-label="Custom field"
          onSubmit={(e) => {
            e.preventDefault();
            apply();
          }}
        >
          <label>
            Custom field
            <select
              value={field}
              onChange={(e) => {
                setField(Number((e.target as HTMLSelectElement).value));
                setOp("");
                setValue(null);
              }}
            >
              <option value={0}>Choose…</option>
              {customFields.value.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          </label>
          {def && (
            <>
              <select
                aria-label="Condition"
                value={cur[0]}
                onChange={(e) => setOp((e.target as HTMLSelectElement).value)}
              >
                {ops.map(([o, l]) => (
                  <option key={o} value={o}>
                    {l}
                  </option>
                ))}
              </select>
              {cur[2] &&
                (def.data_type === "boolean" ? (
                  <select
                    aria-label="Value"
                    value={String(val)}
                    onChange={(e) => setValue((e.target as HTMLSelectElement).value === "true")}
                  >
                    <option value="true">yes</option>
                    <option value="false">no</option>
                  </select>
                ) : (
                  <CfInput
                    // searching inside a text needs one line, and part of a link is not a valid link
                    def={["longtext", "url"].includes(def.data_type) ? { ...def, data_type: "string" } : def}
                    value={value}
                    onChange={setValue}
                    label="Value"
                  />
                ))}
              <button>Apply</button>
            </>
          )}
        </form>
      )}
      <label class="inline">
        <input
          type="checkbox"
          checked={f.inbox === "true"}
          onChange={(e) => set({ inbox: e.currentTarget.checked ? "true" : "" })}
        />
        In the inbox
      </label>
    </div>
  );
}

/** Every filter in effect, each with a way to drop it: on a phone the filters themselves are folded away. */
export function ActiveFilters({
  f,
  more,
  set,
}: {
  f: Filters;
  more: string;
  set: (patch: Record<string, string>) => void;
}) {
  const chips: [string, Record<string, string>, boolean?][] = [];
  const without = (list: string, id: string) =>
    split(list)
      .filter((x) => x !== id)
      .join(",");
  if (more) chips.push([`Similar to document #${more}`, { more: "" }]);
  if (f.tag === "none") chips.push(["Without any tag", { tag: "" }]);
  else for (const t of split(f.tag)) chips.push([`Tag: ${nameOf(tags.value, Number(t))}`, { tag: without(f.tag, t) }]);
  for (const t of split(f.notag))
    chips.push([`Without tag: ${nameOf(tags.value, Number(t))}`, { notag: without(f.notag, t) }]);
  for (const [key, list, label] of [
    ["correspondent", correspondents, "correspondent"],
    ["type", docTypes, "type"],
    ["storage", storagePaths, "storage path"],
  ] as const) {
    const v = f[key];
    const named = `${label[0].toUpperCase()}${label.slice(1)}: ${nameOf(list.value, Number(v))}`;
    if (v) chips.push([v === "none" ? `Without ${label}` : named, { [key]: "" }]);
  }
  if (f.inbox === "true") chips.push(["In the inbox", { inbox: "" }]);
  if (f.from) chips.push([`From ${fmtDate(f.from)}`, { from: "" }]);
  if (f.to) chips.push([`Until ${fmtDate(f.to)}`, { to: "" }]);
  const cf = parseCf(f.cf);
  if (cf) chips.push([describeCf(cf, customFields.value), { cf: "" }]);
  const extra = parseExtra(f.extra);
  for (const [i, [type, v]] of extra.entries()) {
    const rule = describeRule(type);
    const rest = { extra: formatExtra(extra.filter((_, n) => n !== i)) };
    if (!rule) {
      chips.push([`Unknown filter ${type}, not applied`, rest, true]);
      continue;
    }
    const names = rule.kind
      ? split(v)
          .map((id) => nameOf(LISTS[rule.kind!].value, Number(id)))
          .join(", ")
      : v;
    chips.push([`${rule.label}${names ? `: ${names}` : ""}`, rest]);
  }
  if (!chips.length && !f.query) return null;
  return (
    <div class="chips active-filters" role="group" aria-label="Active filters">
      {chips.map(([label, patch, bad]) => (
        <button
          key={label}
          class={`chip on${bad ? " bad" : ""}`}
          onClick={() => set(patch)}
          aria-label={`Remove filter ${label}`}
        >
          {label} ×
        </button>
      ))}
      <button class="chip" onClick={() => set({ ...NO_FILTERS, more: "" })}>
        Clear filters
      </button>
    </div>
  );
}
