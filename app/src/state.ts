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

// ---- Desireds ----

/** How a desired stands. `unmarked`: nothing in working memory says either way. */
export type DesiredStatus = "achieved" | "unachieved" | "failed" | "unmarked";

export interface Desired {
  /** Its identifier (or the constant, for `^desired foo`). */
  id: string;
  status: DesiredStatus;
  /** What it asks for, in one line: `on(b1, b2)`, `mug: clean true`. */
  text: string;
  /** Desireds that would do instead of this one (`^disjunction`). */
  alternatives: string[];
}

/** One structure of desireds on a state, all of which are to be achieved. */
export interface DesiredGroup {
  /** The structure's identifier; none for `^desired` directly on the state. */
  id?: string;
  kind: "desireds" | "termination-desireds" | "desired";
  /** Conditions to keep, not a goal to reach (`^standing true`). */
  standing: boolean;
  /** The state's own mark for the whole structure. */
  outcome?: "achieved" | "failed";
  desireds: Desired[];
}

const SUCCESS = new Set(["success", "required-success"]);
const FAILURE = new Set(["failure", "partial-failure", "prohibit-failure", "lose"]);
/** Attributes of a desired's object that are bookkeeping, not what is asked for. */
const OBJECT_BOOKKEEPING = new Set(["object-handle", "duplicate-of", "anchored", "origin-object-handle"]);
const DESIRED_BOOKKEEPING = new Set(["disjunction", "duplicate-of", "copied-from"]);

/**
 * The desireds of a state and how they stand, as the Soar library writes
 * them: `(<s> ^desireds <ds>)` with `^desired`, `^achieved` and
 * `^unachieved` on `<ds>` (World-Conventions L8). The older form of the
 * selection space, `(<s> ^desired <d>)`, is read too: there the state's
 * `^success <d>` or `^failure <d>` is the only mark.
 */
export function desiredsOf(index: WmIndex, state: string): DesiredGroup[] {
  const own = index.children(state).filter((w) => !w.acceptable);
  const outcomeOf = (value: string): DesiredGroup["outcome"] =>
    own.some((w) => SUCCESS.has(w.attr) && w.value === value)
      ? "achieved"
      : own.some((w) => FAILURE.has(w.attr) && w.value === value)
        ? "failed"
        : undefined;
  const desired = (id: string, status: DesiredStatus): Desired => ({
    id,
    status,
    text: describeDesired(index, id),
    alternatives: values(index, id, "disjunction"),
  });

  const groups: DesiredGroup[] = [];
  for (const kind of ["desireds", "termination-desireds"] as const) {
    for (const id of values(index, state, kind)) {
      const achieved = new Set(values(index, id, "achieved"));
      const unachieved = new Set(values(index, id, "unachieved"));
      groups.push({
        id,
        kind,
        standing: values(index, id, "standing").includes("true"),
        outcome: outcomeOf(id),
        desireds: values(index, id, "desired").map((d) =>
          desired(d, achieved.has(d) ? "achieved" : unachieved.has(d) ? "unachieved" : "unmarked"),
        ),
      });
    }
  }
  const plain = values(index, state, "desired");
  if (plain.length > 0) {
    groups.push({
      kind: "desired",
      standing: false,
      desireds: plain.map((d) => desired(d, outcomeOf(d) ?? "unachieved")),
    });
  }
  return groups;
}

function values(index: WmIndex, id: string, attr: string): string[] {
  return index
    .children(id)
    .filter((w) => w.attr === attr && !w.acceptable)
    .map((w) => w.value);
}

/** A constant without its `|quotes|`. */
function plainText(value: string): string {
  return value.length > 2 && value.startsWith("|") && value.endsWith("|") ? value.slice(1, -1) : value;
}

/** What a desired asks for, in one line. */
function describeDesired(index: WmIndex, id: string): string {
  const handleOf = (v: string) => values(index, v, "object-handle")[0];
  const parts = index
    .children(id)
    .filter((w) => !w.acceptable && !DESIRED_BOOKKEEPING.has(w.attr))
    .map((w) => {
      const handle = handleOf(w.value);
      if (w.attr === "object" && handle !== undefined) {
        const asked = index.children(w.value).filter((a) => !a.acceptable && !OBJECT_BOOKKEEPING.has(a.attr));
        // With only a handle, the object is to be found in the world.
        const text = asked.map((a) => `${a.attr} ${describeValue(index, a.value, [id, w.value])}`).join(", ");
        return `${plainText(handle)}: ${text || "anchored"}`;
      }
      if (w.attr === "holding-object" && handle !== undefined) return `holding ${plainText(handle)}`;
      const args = ["argument1", "argument2"].map((a) => values(index, w.value, a)[0]);
      if (args[0] !== undefined && args[1] !== undefined) {
        return `${w.attr}(${args.map((a) => describeValue(index, a!, [id])).join(", ")})`;
      }
      return `${w.attr} ${describeValue(index, w.value, [id])}`;
    });
  return parts.join(", ");
}

/** How many levels below a desired are spelled out. */
const DESCRIBE_DEPTH = 3;

/** An object by its handle or name, any other structure by its attributes. */
function describeValue(index: WmIndex, value: string, above: string[]): string {
  if (!isIdentifier(value)) return plainText(value);
  const label = values(index, value, "object-handle")[0] ?? values(index, value, "name")[0];
  if (label !== undefined && !isIdentifier(label)) return plainText(label);
  const own = index.children(value).filter((w) => !w.acceptable);
  if (own.length === 0 || above.includes(value) || above.length > DESCRIBE_DEPTH) return value;
  return `(${own.map((w) => `${w.attr} ${describeValue(index, w.value, [...above, value])}`).join(", ")})`;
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
