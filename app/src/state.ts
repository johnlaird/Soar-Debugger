// Shapes of the core's state answers (crates/core/src/state.rs) and the
// pure helpers the state views use: indexing working memory, change marks,
// and WME-pattern search.

export interface Wme {
  timetag: number;
  id: string;
  attr: string;
  value: string;
  /** An acceptable preference (`+`), listed beside the WMEs. */
  acceptable?: boolean;
}

export interface GoalState {
  id: string;
  depth: number;
  impasse?: string;
  operator?: { id: string; name: string };
  startDecision?: number;
  traceIndex?: number;
}

export interface WmView {
  decision: number;
  /** The decision changes are measured from. */
  since?: number;
  stack: GoalState[];
  wmes: Wme[];
  added: number[];
  removed: Wme[];
  /** Rebuilt from the history for an earlier decision. */
  lookingBack?: boolean;
}

export interface Preference {
  kind: string;
  value: string;
  support?: string;
  rule?: string;
  other?: string;
}

export interface Candidate {
  id: string;
  name: string;
  preferences: Preference[];
  probability?: number;
  numericValue?: number;
}

export interface WmeSupport {
  id: string;
  attr: string;
  value: string;
  support?: string;
  rule?: string;
}

/** What the developer has clicked: shared by every view. */
export interface Selection {
  /** An identifier: a state, an operator or any other. */
  id?: string;
  /** The state whose operator preferences are shown. */
  prefState?: string;
}

export function isIdentifier(s: string): boolean {
  return /^[A-Z][0-9]+$/.test(s);
}

/** Working memory indexed for the views. */
/** A row of the state stack: a state, or a run of like states folded to one line. */
export type StackRow =
  | { kind: "state"; state: GoalState }
  | { kind: "run"; states: GoalState[]; impasse: string };

/** Runs of this many states or more with the same impasse and no operator fold. */
export const FOLD_RUN = 5;

/**
 * The state stack with long runs of the same impasse folded: the first and
 * last state of a run stay, the ones between become one row. A runaway
 * stack of a hundred `state no-change` substates then takes three lines.
 */
export function foldStack(stack: GoalState[], keep?: string): StackRow[] {
  const rows: StackRow[] = [];
  let i = 0;
  while (i < stack.length) {
    const s = stack[i]!;
    let j = i;
    while (
      s.impasse &&
      !s.operator &&
      j + 1 < stack.length &&
      stack[j + 1]!.impasse === s.impasse &&
      !stack[j + 1]!.operator
    ) {
      j++;
    }
    const between = stack.slice(i + 1, j);
    if (j - i + 1 >= FOLD_RUN && !between.some((b) => b.id === keep)) {
      rows.push({ kind: "state", state: s });
      rows.push({ kind: "run", states: between, impasse: s.impasse! });
      rows.push({ kind: "state", state: stack[j]! });
    } else {
      for (const b of stack.slice(i, j + 1)) rows.push({ kind: "state", state: b });
    }
    i = j + 1;
  }
  return rows;
}

export class WmIndex {
  readonly byId = new Map<string, Wme[]>();
  readonly removedById = new Map<string, Wme[]>();
  readonly added: Set<number>;

  constructor(readonly view: WmView) {
    this.added = new Set(view.added);
    for (const w of view.wmes) push(this.byId, w.id, w);
    for (const w of view.removed) push(this.removedById, w.id, w);
    for (const list of this.byId.values()) list.sort(byAttr);
    for (const list of this.removedById.values()) list.sort(byAttr);
  }

  /** WMEs of an identifier (acceptable preferences included). */
  children(id: string): Wme[] {
    return this.byId.get(id) ?? [];
  }

  removed(id: string): Wme[] {
    return this.removedById.get(id) ?? [];
  }

  has(id: string): boolean {
    return this.byId.has(id);
  }

  /** Whether an identifier is in working memory, even with no WMEs of its own. */
  present(id: string): boolean {
    return this.has(id) || this.view.wmes.some((w) => w.value === id && !w.acceptable);
  }

  /** The identifiers that point to one, each with the WMEs that do. */
  parents(id: string): { id: string; wmes: Wme[] }[] {
    const out: { id: string; wmes: Wme[] }[] = [];
    for (const [parent, list] of this.byId) {
      if (parent === id) continue;
      const wmes = list.filter((w) => w.value === id && !w.acceptable);
      if (wmes.length > 0) out.push({ id: parent, wmes });
    }
    return out;
  }

  /** The deepest state, where the inspector starts. */
  bottomState(): string | undefined {
    return this.view.stack[this.view.stack.length - 1]?.id;
  }

  /** The state an identifier is the selected operator of, if any. */
  stateOfOperator(id: string): string | undefined {
    return this.view.stack.find((s) => s.operator?.id === id)?.id;
  }
}

function push<K, V>(map: Map<K, V[]>, key: K, value: V) {
  const list = map.get(key);
  if (list) list.push(value);
  else map.set(key, [value]);
}

function byAttr(a: Wme, b: Wme) {
  return a.attr < b.attr ? -1 : a.attr > b.attr ? 1 : a.timetag - b.timetag;
}

// ---- WME-pattern search ----

/**
 * A pattern such as `(<s> ^desired.jug <j>)`, `(S1 ^jug <j>)` or
 * `(<o> ^name fill)`. Variables (`<x>`) and `*` match anything; a dotted
 * attribute path follows identifiers.
 */
export interface WmePattern {
  id: string;
  path: string[];
  value: string;
}

export function parsePattern(text: string): WmePattern | null {
  const m = /^\(\s*(\S+)\s+\^(\S+)(?:\s+(\S+))?\s*\)$/.exec(text.trim());
  if (!m?.[1] || !m[2]) return null;
  return { id: m[1], path: m[2].split("."), value: m[3] ?? "*" };
}

function isVar(s: string) {
  return s === "*" || (s.startsWith("<") && s.endsWith(">"));
}

/** A WME the pattern reached, with the identifier it started from. */
export interface PatternHit {
  root: string;
  wme: Wme;
}

/** The WMEs that complete the pattern: the last step of each path. */
export function matchPattern(index: WmIndex, pattern: WmePattern): PatternHit[] {
  const roots = isVar(pattern.id) ? [...index.byId.keys()] : [pattern.id];
  const hits: PatternHit[] = [];
  for (const root of roots) {
    let frontier: string[] = [root];
    for (let i = 0; i < pattern.path.length; i++) {
      const attr = pattern.path[i] ?? "*";
      const last = i === pattern.path.length - 1;
      const next: string[] = [];
      for (const id of frontier) {
        for (const w of index.children(id)) {
          if (w.acceptable) continue;
          if (!isVar(attr) && w.attr !== attr) continue;
          if (last) {
            if (isVar(pattern.value) || w.value === pattern.value) hits.push({ root, wme: w });
          } else next.push(w.value);
        }
      }
      frontier = next;
    }
  }
  return hits;
}
