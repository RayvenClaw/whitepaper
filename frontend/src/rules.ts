// Saved views store filters as paperless-ngx "filter rules" so other clients can read them.
// rule types: 3 correspondent is, 4 document type is, 5 is in inbox, 6 has tag, 20 full-text query, 25 storage path is.
import { qs } from "./api";

export interface Filters {
  query: string;
  tag: string;
  correspondent: string;
  type: string;
  storage: string;
  inbox: string;
}
export type Rule = { rule_type: number; value: string | null };

export function toRules(f: Filters): Rule[] {
  const r: Rule[] = [];
  if (f.query) r.push({ rule_type: 20, value: f.query });
  if (f.tag) r.push({ rule_type: 6, value: f.tag });
  if (f.correspondent) r.push({ rule_type: 3, value: f.correspondent });
  if (f.type) r.push({ rule_type: 4, value: f.type });
  if (f.storage) r.push({ rule_type: 25, value: f.storage });
  if (f.inbox === "true") r.push({ rule_type: 5, value: "true" });
  return r;
}

export function fromRules(rules: Rule[]): Filters {
  const f: Filters = { query: "", tag: "", correspondent: "", type: "", storage: "", inbox: "" };
  for (const { rule_type, value } of rules) {
    const v = value ?? "";
    if (rule_type === 20 || rule_type === 19) f.query = v;
    else if (rule_type === 6 && !f.tag) f.tag = v;
    else if (rule_type === 3) f.correspondent = v;
    else if (rule_type === 4) f.type = v;
    else if (rule_type === 25) f.storage = v;
    else if (rule_type === 5) f.inbox = "true";
  }
  return f;
}

/** The document list with a saved view's filters; the same URL the filter form itself produces. */
export const viewHref = (v: { filter_rules: Rule[]; sort_field: string | null; sort_reverse: boolean }) =>
  `/documents?${qs({
    ...fromRules(v.filter_rules),
    ordering: v.sort_field ? (v.sort_reverse ? "-" : "") + v.sort_field : "",
  })}`;
