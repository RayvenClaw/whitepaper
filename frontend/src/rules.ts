// Saved views store filters as paperless-ngx "filter rules" so other clients can read them.
// The document list keeps the same filters in its URL. Rules the filter form has no field for travel along in
// `extra`, so a view made by another client still shows exactly its documents.
import { qs } from "./api";

export interface Filters {
  query: string;
  /** Tag ids the document must all have ("1,2"), or "none" for documents without any tag. */
  tag: string;
  /** Tag ids the document must not have. */
  notag: string;
  /** An id, or "none" for documents without one. */
  correspondent: string;
  type: string;
  storage: string;
  inbox: string;
  /** First and last day of the document date. */
  from: string;
  to: string;
  /** One custom field condition as JSON: [field id, operator, value]. */
  cf: string;
  /** JSON list of [rule type, value] pairs without a form field. */
  extra: string;
}
export type Rule = { rule_type: number; value: string | null };
type Kind = "tag" | "correspondent" | "type" | "storage";

export const NO_FILTERS: Filters = {
  query: "",
  tag: "",
  notag: "",
  correspondent: "",
  type: "",
  storage: "",
  inbox: "",
  from: "",
  to: "",
  cf: "",
  extra: "",
};

/** Rule type → API parameter, description, and what its ids refer to. The ids in one parameter are joined by commas. */
const RULES: Record<number, [param: string, label: string, kind?: Kind]> = {
  0: ["title__icontains", "Title contains"],
  1: ["content__icontains", "Content contains"],
  2: ["archive_serial_number", "Archive serial number is"],
  3: ["correspondent__id", "Correspondent is", "correspondent"],
  4: ["document_type__id", "Type is", "type"],
  5: ["is_in_inbox", "In inbox"],
  6: ["tags__id__all", "Has tag", "tag"],
  7: ["is_tagged", "Has any tag"],
  8: ["created__date__lt", "Created before"],
  9: ["created__date__gt", "Created after"],
  10: ["created__year", "Created in year"],
  11: ["created__month", "Created in month"],
  12: ["created__day", "Created on day"],
  13: ["added__date__lt", "Added before"],
  14: ["added__date__gt", "Added after"],
  15: ["modified__date__lt", "Modified before"],
  16: ["modified__date__gt", "Modified after"],
  17: ["tags__id__none", "Without tag", "tag"],
  18: ["archive_serial_number__isnull", "Without archive serial number"],
  19: ["title_content", "Title or content contains"],
  20: ["query", "Search"],
  21: ["more_like_id", "Similar to document"],
  22: ["tags__id__in", "Has any of the tags", "tag"],
  23: ["archive_serial_number__gt", "Archive serial number above"],
  24: ["archive_serial_number__lt", "Archive serial number below"],
  25: ["storage_path__id", "Storage path is", "storage"],
  26: ["correspondent__id__in", "Correspondent is one of", "correspondent"],
  27: ["correspondent__id__none", "Correspondent is not", "correspondent"],
  28: ["document_type__id__in", "Type is one of", "type"],
  29: ["document_type__id__none", "Type is not", "type"],
  30: ["storage_path__id__in", "Storage path is one of", "storage"],
  31: ["storage_path__id__none", "Storage path is not", "storage"],
  32: ["owner__id", "Owner is user"],
  33: ["owner__id__in", "Owner is one of users"],
  34: ["owner__isnull", "Without owner"],
  35: ["owner__id__none", "Owner is not user"],
  36: ["custom_fields__icontains", "Custom fields contain"],
  37: ["shared_by__id", "Shared by user"],
  38: ["custom_fields__id__all", "Has custom fields"],
  39: ["custom_fields__id__in", "Has any of the custom fields"],
  40: ["custom_fields__id__none", "Without custom fields"],
  41: ["has_custom_fields", "Has any custom field"],
  42: ["custom_field_query", "Custom field condition"],
  43: ["created__date__lte", "Created until"],
  44: ["created__date__gte", "Created from"],
  45: ["added__date__lte", "Added until"],
  46: ["added__date__gte", "Added from"],
  47: ["mime_type", "File type is"],
  48: ["title_search", "Title search"],
  49: ["text", "Text search"],
};

export type Extra = [rule: number, value: string][];
export function parseExtra(s: string): Extra {
  try {
    const v = JSON.parse(s || "[]");
    return Array.isArray(v) ? v.filter((x) => Array.isArray(x) && typeof x[0] === "number") : [];
  } catch {
    return [];
  }
}
export const formatExtra = (e: Extra) => (e.length ? JSON.stringify(e) : "");
/** What an extra rule means; `null` if this server cannot apply it. */
export const describeRule = (type: number) => (RULES[type] ? { label: RULES[type][1], kind: RULES[type][2] } : null);

export type CfCondition = [field: number, op: string, value: unknown];
export function parseCf(s: string | null): CfCondition | null {
  try {
    const v = JSON.parse(s || "null");
    return Array.isArray(v) && v.length === 3 && typeof v[0] === "number" && typeof v[1] === "string"
      ? (v as CfCondition)
      : null;
  } catch {
    return null;
  }
}

const ids = (s: string) => s.split(",").filter(Boolean);

export function toRules(f: Filters): Rule[] {
  const r: Rule[] = [];
  const one = (rule_type: number, value: string) => {
    if (value) r.push({ rule_type, value: value === "none" ? null : value });
  };
  one(20, f.query);
  if (f.tag === "none") r.push({ rule_type: 7, value: "false" });
  else for (const t of ids(f.tag)) one(6, t);
  for (const t of ids(f.notag)) one(17, t);
  one(3, f.correspondent);
  one(4, f.type);
  one(25, f.storage);
  if (f.inbox === "true") one(5, "true");
  one(44, f.from);
  one(43, f.to);
  one(42, f.cf);
  for (const [rule_type, value] of parseExtra(f.extra)) r.push({ rule_type, value });
  return r;
}

export function fromRules(rules: Rule[]): Filters {
  const f: Filters = { ...NO_FILTERS };
  const extra: Extra = [];
  const count = (t: number) => rules.filter((r) => r.rule_type === t).length;
  const join = (list: string, v: string) => (list ? `${list},${v}` : v);
  for (const { rule_type, value } of rules) {
    const v = value ?? "";
    const isDay = /^\d{4}-\d{2}-\d{2}$/.test(v);
    // "one of" a single entry is the same as "is", which the form can show
    const single = count(rule_type) === 1 && !v.includes(",");
    if ((rule_type === 20 || rule_type === 19) && !f.query) f.query = v;
    else if ((rule_type === 6 || (rule_type === 22 && single)) && v && f.tag !== "none") f.tag = join(f.tag, v);
    else if (rule_type === 7 && v === "false" && !f.tag) f.tag = "none";
    else if (rule_type === 17 && v) f.notag = join(f.notag, v);
    else if (rule_type === 3 || (rule_type === 26 && single && !f.correspondent)) f.correspondent = v || "none";
    else if (rule_type === 4 || (rule_type === 28 && single && !f.type)) f.type = v || "none";
    else if (rule_type === 25 || (rule_type === 30 && single && !f.storage)) f.storage = v || "none";
    else if (rule_type === 5 && v !== "false") f.inbox = "true";
    else if (rule_type === 44 && isDay) f.from = v;
    else if (rule_type === 43 && isDay) f.to = v;
    else if (rule_type === 42 && !f.cf && parseCf(v)) f.cf = v;
    else extra.push([rule_type, v]);
  }
  f.extra = formatExtra(extra);
  return f;
}

/** The parameters of `/api/documents/` for these filters. */
export function toApi(f: Filters): Record<string, string> {
  const out: Record<string, string> = {};
  const rel = (name: string, v: string) => {
    if (v === "none") out[`${name}__isnull`] = "true";
    else if (v) out[`${name}__id`] = v;
  };
  if (f.query) out.query = f.query;
  if (f.tag === "none") out.is_tagged = "false";
  else if (f.tag) out.tags__id__all = f.tag;
  if (f.notag) out.tags__id__none = f.notag;
  rel("correspondent", f.correspondent);
  rel("document_type", f.type);
  rel("storage_path", f.storage);
  if (f.inbox) out.is_in_inbox = f.inbox;
  if (f.from) out.created__date__gte = f.from;
  if (f.to) out.created__date__lte = f.to;
  if (f.cf) out.custom_field_query = f.cf;
  for (const [type, value] of parseExtra(f.extra)) {
    const param = RULES[type]?.[0];
    if (!param) continue;
    if (!out[param]) out[param] = value || (param.endsWith("__isnull") ? "true" : "");
    else if (param === "custom_field_query") out[param] = `["AND",[${out[param]},${value}]]`;
    else if (/__id(__|$)/.test(param)) out[param] += `,${value}`;
    else out[param] = value;
  }
  return out;
}

export const viewFilters = (v: { filter_rules: Rule[] }) => fromRules(v.filter_rules);
export const viewOrder = (v: { sort_field: string | null; sort_reverse: boolean }) =>
  v.sort_field ? (v.sort_reverse ? "-" : "") + v.sort_field : "";

/** The document list with a saved view's filters; the same URL the filter form itself produces. */
export const viewHref = (v: { filter_rules: Rule[]; sort_field: string | null; sort_reverse: boolean }) =>
  `/documents?${qs({ ...viewFilters(v), ordering: viewOrder(v) })}`;
