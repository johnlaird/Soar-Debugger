// Shapes of the core's rule answers (crates/core/src/rules.rs and
// crates/core/src/session/rule_requests.rs) and the pure helpers the rule
// views use.

import type { Wme } from "./state";

export interface RuleInfo {
  name: string;
  /** user, default, chunk, justification or template. */
  kind: string;
  /** propose, apply, elaborate, chunk, justification, template or other. */
  role: string;
  file?: string;
  line?: number;
  firings: number;
}

export interface MatchCondition {
  kind: "condition" | "nccStart" | "nccEnd";
  text: string;
  count?: number;
  failing?: boolean;
  depth: number;
  negated?: boolean;
  left?: Wme[][];
  right?: Wme[];
}

export interface Instantiation {
  wmes: Wme[];
  bindings: Record<string, string>;
}

export interface Matches {
  conditions: MatchCondition[];
  complete: number;
  matched: number;
  total: number;
  instantiations: Instantiation[];
}

export interface Firing {
  decision: number;
  index: number;
  depth: number;
}

export interface RuleDetail {
  name: string;
  text: string;
  file?: string | null;
  line?: number | null;
  endLine?: number | null;
  source?: string | null;
  /** The text entered in the agent, when the file's is different. */
  entered?: string | null;
  firings: number;
  matches: Matches;
  history: Firing[];
  breakpoint: boolean;
}

export interface WhyNotCandidate {
  rule: string;
  action: string;
  exact: boolean;
  matched: number;
  total: number;
  complete: number;
  failing?: string;
}

export interface WhyNot {
  pattern: string;
  inMemory: Wme[];
  candidates: WhyNotCandidate[];
  more: number;
}

export const ROLES = ["propose", "apply", "elaborate", "chunk", "justification", "other"] as const;

export interface RuleFilter {
  text: string;
  /** Roles to show; empty shows all. */
  roles: string[];
  neverFired: boolean;
}

export function filterRules(rules: RuleInfo[], f: RuleFilter): RuleInfo[] {
  const text = f.text.trim().toLowerCase();
  return rules.filter(
    (r) =>
      (!text || r.name.toLowerCase().includes(text)) &&
      (f.roles.length === 0 || f.roles.includes(r.role)) &&
      (!f.neverFired || r.firings === 0),
  );
}

export function basename(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

export interface RuleGroup {
  file: string | null;
  label: string;
  /** All the group's rules are default rules. */
  defaults: boolean;
  rules: RuleInfo[];
}

/** Groups rules by source file, in the order files were first seen; rules
 * with no file (typed at the prompt, chunks) come last. */
export function groupByFile(rules: RuleInfo[]): RuleGroup[] {
  const groups = new Map<string, RuleGroup>();
  for (const r of rules) {
    const key = r.file ?? (r.kind === "chunk" || r.kind === "justification" ? "\u0000learned" : "\u0000typed");
    let g = groups.get(key);
    if (!g) {
      g = {
        file: r.file ?? null,
        label: r.file
          ? basename(r.file)
          : key === "\u0000learned"
            ? "Learned rules"
            : "Typed at the prompt",
        defaults: true,
        rules: [],
      };
      groups.set(key, g);
    }
    g.rules.push(r);
    if (r.kind !== "default") g.defaults = false;
  }
  const out = [...groups.values()];
  for (const g of out) g.rules.sort((a, b) => (a.line ?? 0) - (b.line ?? 0));
  return out.sort((a, b) => Number(a.file === null) - Number(b.file === null));
}

/** Top-level conditions, numbered from 1 as the rule view shows them. */
export function conditionNumbers(m: Matches): Map<MatchCondition, number> {
  const out = new Map<MatchCondition, number>();
  let n = 0;
  for (const c of m.conditions) {
    if (c.depth === 0 && c.kind !== "nccEnd") out.set(c, ++n);
  }
  return out;
}

/** The first top-level condition with no match. */
export function failingCondition(m: Matches): MatchCondition | undefined {
  return m.conditions.find((c) => c.failing && c.depth === 0);
}

/** One sentence on whether the rule matches, and if not, where it stops. */
export function matchSummary(m: Matches): string {
  if (m.complete > 0) {
    const n = m.complete;
    return `Matches now: ${n} instantiation${n === 1 ? "" : "s"}.`;
  }
  const failing = failingCondition(m);
  if (!failing) return "Does not match.";
  const nums = conditionNumbers(m);
  let number = nums.get(failing);
  if (number === undefined) {
    // A negation's end line: number it by its start.
    const at = m.conditions.indexOf(failing);
    for (let i = at; i >= 0; i--) {
      const c = m.conditions[i];
      if (c && c.kind === "nccStart" && c.depth === 0) {
        number = nums.get(c);
        break;
      }
    }
  }
  const what = failing.negated
    ? "is blocked: working memory has what it tests for"
    : "has no match";
  const closest = failing.right?.length
    ? " The closest WMEs are shown beside it."
    : failing.negated
      ? ""
      : " No WME passes its own tests.";
  return `Does not match: condition ${number ?? "?"} ${what}.${closest}`;
}

/** A condition beside the WME that matched it, in one match shown whole. */
export interface MatchedRow {
  condition: MatchCondition;
  /** The WME that matched a positive condition. */
  wme?: Wme;
  /** The condition after the last one matched (a partial match). */
  failing?: boolean;
}

/**
 * Pairs a match's WMEs with the rule's conditions: positive top-level
 * conditions take the WMEs in order (Soar prints both in rete order, and a
 * token has no WMEs for negations). For a partial match, `wmes` match the
 * conditions before `upTo`, which is shown as where matching stops. Null when
 * the WMEs and conditions don't line up.
 */
export function alignMatch(m: Matches, wmes: Wme[], upTo?: MatchCondition): MatchedRow[] | null {
  const end = upTo ? m.conditions.indexOf(upTo) : m.conditions.length;
  if (end < 0) return null;
  const shown = m.conditions.slice(0, end);
  const positive = shown.filter((c) => c.depth === 0 && c.kind === "condition" && !c.negated);
  if (positive.length !== wmes.length) return null;
  let next = 0;
  const rows: MatchedRow[] = shown.map((c) =>
    c.depth === 0 && c.kind === "condition" && !c.negated ? { condition: c, wme: wmes[next++] } : { condition: c },
  );
  if (upTo) rows.push({ condition: upTo, failing: true });
  return rows;
}

/**
 * The matches one can show whole: each complete instantiation, or, when
 * there is none, the partial matches that reach the failing condition.
 */
export function shownMatches(m: Matches): { complete: boolean; tokens: Wme[][]; failing?: MatchCondition } {
  if (m.instantiations.length > 0) return { complete: true, tokens: m.instantiations.map((i) => i.wmes) };
  const failing = failingCondition(m);
  return { complete: false, tokens: failing?.left ?? [], failing };
}

/** Variables a person wrote, without those Soar names itself (`<e*1>`). */
export function namedVariables(insts: Instantiation[]): string[] {
  const vars = new Set<string>();
  for (const i of insts) for (const v of Object.keys(i.bindings)) if (!v.includes("*")) vars.add(v);
  return [...vars];
}

export function wmeText(w: Wme): string {
  return `(${w.id} ^${w.attr} ${w.value})`;
}

/** Firings per decision, for the history chart. */
export function firingsByDecision(history: Firing[]): { decision: number; count: number; index: number }[] {
  const out: { decision: number; count: number; index: number }[] = [];
  for (const f of history) {
    const last = out[out.length - 1];
    if (last && last.decision === f.decision) last.count++;
    else out.push({ decision: f.decision, count: 1, index: f.index });
  }
  return out;
}

/** One line of a comparison: kept, taken out or put in. */
export interface DiffLine {
  kind: "same" | "del" | "add";
  text: string;
}

/**
 * The lines that differ between two texts, in order (longest common
 * subsequence; rules are short, so the quadratic table is fine).
 */
export function lineDiff(before: string, after: string): DiffLine[] {
  const a = before.replace(/\s+$/, "").split("\n");
  const b = after.replace(/\s+$/, "").split("\n");
  const same = (i: number, j: number) => (a[i] ?? "").trimEnd() === (b[j] ?? "").trimEnd();
  // t(i, j): the longest common run of lines of a from i and b from j.
  const width = b.length + 1;
  const table = new Array<number>((a.length + 1) * width).fill(0);
  const t = (i: number, j: number) => table[i * width + j] ?? 0;
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      table[i * width + j] = same(i, j) ? t(i + 1, j + 1) + 1 : Math.max(t(i + 1, j), t(i, j + 1));
  const out: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && same(i, j)) {
      out.push({ kind: "same", text: b[j] ?? "" });
      i++;
      j++;
    } else if (j >= b.length || (i < a.length && t(i + 1, j) >= t(i, j + 1))) {
      out.push({ kind: "del", text: a[i++] ?? "" });
    } else {
      out.push({ kind: "add", text: b[j++] ?? "" });
    }
  }
  return out;
}
