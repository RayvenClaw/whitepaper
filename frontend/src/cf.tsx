// Custom fields: editing a value, and the conditions the document filter offers for each type.
import type { CustomField } from "./api";
import type { CfCondition } from "./rules";
import { fmtDate } from "./ui";

export const CF_TYPES: Record<string, string> = {
  string: "Text",
  longtext: "Long text",
  integer: "Whole number",
  float: "Number",
  monetary: "Amount of money",
  date: "Date",
  boolean: "Yes / no",
  select: "Selection",
  url: "Link",
  documentlink: "Linked documents",
};

/** The input for one custom field value. */
export function CfInput({
  def,
  value,
  disabled,
  onChange,
  label,
}: {
  def: CustomField | undefined;
  value: unknown;
  disabled?: boolean;
  onChange: (v: unknown) => void;
  /** Only where no <label> surrounds the input. */
  label?: string;
}) {
  const str = value == null ? "" : String(value);
  const text = (e: Event) => (e.target as HTMLInputElement).value;
  const common = { disabled, "aria-label": label };
  switch (def?.data_type) {
    case "boolean":
      return (
        <input
          type="checkbox"
          checked={!!value}
          {...common}
          onChange={(e) => onChange((e.target as HTMLInputElement).checked)}
        />
      );
    case "integer":
    case "float":
      return (
        <input
          type="number"
          step={def.data_type === "float" ? "any" : "1"}
          value={str}
          {...common}
          onInput={(e) => onChange(text(e) === "" ? null : Number(text(e)))}
        />
      );
    case "date":
      return <input type="date" value={str} {...common} onInput={(e) => onChange(text(e) || null)} />;
    case "select":
      return (
        <select value={str} {...common} onChange={(e) => onChange(text(e) || null)}>
          <option value="">—</option>
          {(def.extra_data?.select_options ?? []).map((o) => (
            <option key={o.id} value={o.id}>
              {o.label}
            </option>
          ))}
        </select>
      );
    case "documentlink":
      return (
        <input
          value={Array.isArray(value) ? value.join(", ") : ""}
          {...common}
          placeholder="document ids, comma separated"
          onChange={(e) =>
            onChange(
              text(e)
                .split(",")
                .map((x) => Number(x.trim()))
                .filter((x) => x > 0),
            )
          }
        />
      );
    case "longtext":
      return (
        <textarea value={str} {...common} onInput={(e) => onChange((e.target as HTMLTextAreaElement).value || null)} />
      );
    case "url":
      return <input type="url" value={str} {...common} onInput={(e) => onChange(text(e) || null)} />;
    default:
      return (
        <input
          type="text"
          value={str}
          {...common}
          onInput={(e) => onChange(text(e) || null)}
          placeholder={def?.data_type === "monetary" ? `${def.extra_data?.default_currency || "EUR"}12.50` : ""}
        />
      );
  }
}

/** The conditions offered for a field: [operator, label, needs a value]. Amounts are stored as text ("EUR12.50"). */
export function cfOps(type: string | undefined): [string, string, boolean][] {
  const present: [string, string, boolean][] = [
    ["exists", "is on the document", false],
    ["missing", "is not on the document", false],
  ];
  switch (type) {
    case "integer":
    case "float":
      return [["exact", "is", true], ["gte", "is at least", true], ["lte", "is at most", true], ...present];
    case "date":
      return [["exact", "is", true], ["gte", "is from", true], ["lte", "is until", true], ...present];
    case "boolean":
    case "select":
      return [["exact", "is", true], ...present];
    case "documentlink":
      return present;
    default:
      return [["icontains", "contains", true], ...present];
  }
}

/** A value as it is read, not edited. */
export function showCf(def: CustomField | undefined, value: unknown): string {
  if (value == null || value === "") return "";
  switch (def?.data_type) {
    case "boolean":
      return value ? "yes" : "no";
    case "date":
      return fmtDate(String(value));
    case "select":
      return def.extra_data?.select_options?.find((o) => o.id === value)?.label ?? String(value);
    case "documentlink":
      return Array.isArray(value) ? value.map((id) => `#${id}`).join(", ") : "";
    case "monetary":
      // stored as "EUR12.50"
      return String(value).replace(/^([A-Z]{3})(?=[\d-])/, "$1 ");
    default:
      return String(value);
  }
}

export function describeCf([id, op, value]: CfCondition, fields: CustomField[]): string {
  const def = fields.find((f) => f.id === id);
  const name = def?.name ?? `Field #${id}`;
  if (op === "exists") return `${name} is ${value === false ? "not " : ""}on the document`;
  const label = cfOps(def?.data_type).find(([o]) => o === op)?.[1] ?? op;
  return `${name} ${label} ${def ? showCf(def, value) : value}`;
}
