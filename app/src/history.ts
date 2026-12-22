// Shapes of the core's time answers (crates/core/src/history.rs and
// breakpoints.rs) and the pure helpers the timeline uses: turning
// per-decision goal-stack lines into bars, and describing breakpoints.

import type { GoalState } from "./state";

export interface StackLine {
  depth: number;
  kind: "operator" | "state";
  id: string;
  /** The operator's name, or the impasse. */
  name: string;
}

export interface DecisionRecord {
  decision: number;
  traceIndex: number;
  lines: StackLine[];
  firings: number;
  changes: number;
  outputs?: string[];
  errors?: string[];
  hits?: number[];
  /** Semantic and episodic memory activity, like `smem query` (stage 5). */
  memory?: string[];
  /** Working-memory size at the end of the decision, once known. */
  wmSize?: number;
}

export interface HistoryView {
  recording: boolean;
  /** Fast Execution is on, so nothing is being recorded. */
  fast?: boolean;
  path: string;
  size: number;
  error?: string | null;
  current: number;
  first: number;
  last: number;
  from: number;
  to: number;
  gaps: number[];
  stackAtStart: GoalState[];
  records: DecisionRecord[];
}

/** A bar on the timeline: an operator or an impasse substate, at a depth. */
export interface Span {
  depth: number;
  kind: "operator" | "state";
  id: string;
  label: string;
  /** First decision, and the decision after the last. */
  start: number;
  end: number;
}

/**
 * Bars for decisions `from` to `to`: an operator lasts until another line at
 * its depth or above, or an impasse under it other than an operator
 * no-change; an impasse substate until a line above it. Bars open
 * when the window starts come from the goal stack at that point.
 */
export function spans(stackAtStart: GoalState[], records: DecisionRecord[], from: number, to: number): Span[] {
  const done: Span[] = [];
  // Open bars by depth: the substate's bar and its operator's bar.
  const openState = new Map<number, Span>();
  const openOp = new Map<number, Span>();
  for (const g of stackAtStart) {
    if (g.depth > 1) {
      openState.set(g.depth, {
        depth: g.depth,
        kind: "state",
        id: g.id,
        label: g.impasse ?? "",
        start: Math.max(from, g.startDecision ?? from),
        end: to + 1,
      });
    }
    if (g.operator) {
      openOp.set(g.depth, {
        depth: g.depth,
        kind: "operator",
        id: g.operator.id,
        label: g.operator.name,
        start: from,
        end: to + 1,
      });
    }
  }
  const close = (map: Map<number, Span>, keep: (depth: number) => boolean, at: number) => {
    for (const [depth, span] of map) {
      if (!keep(depth)) {
        done.push({ ...span, end: at });
        map.delete(depth);
      }
    }
  };
  for (const r of records) {
    for (const line of r.lines) {
      const k = Math.max(1, line.depth);
      if (line.kind === "operator") {
        close(openOp, (d) => d < k, r.decision);
        close(openState, (d) => d <= k, r.decision);
        openOp.set(k, { depth: k, kind: "operator", id: line.id, label: line.name, start: r.decision, end: to + 1 });
      } else {
        // Only an operator no-change impasse leaves the state above with
        // its operator; under a tie or a state no-change none is selected.
        close(openOp, (d) => d < (line.name === "operator no-change" ? k : k - 1), r.decision);
        close(openState, (d) => d < k, r.decision);
        if (k > 1) {
          openState.set(k, { depth: k, kind: "state", id: line.id, label: line.name, start: r.decision, end: to + 1 });
        }
      }
    }
  }
  for (const s of [...openState.values(), ...openOp.values()]) done.push(s);
  return done.filter((s) => s.end > s.start).sort((a, b) => a.start - b.start || a.depth - b.depth);
}

export type BreakpointCondition =
  | { kind: "decision"; decision: number }
  | { kind: "operator"; name: string; minDepth?: number }
  | { kind: "rule"; name: string }
  | { kind: "wme"; pattern: string; disappears?: boolean }
  | { kind: "impasse"; impasse?: string; minDepth?: number }
  | { kind: "output" }
  | { kind: "input" }
  | { kind: "repeat"; count: number; name?: string };

export type Breakpoint = BreakpointCondition & { id?: number; enabled: boolean; hits?: number };

export interface Hit {
  id: number;
  decision: number;
  description: string;
}

export const BREAKPOINT_KINDS: { kind: BreakpointCondition["kind"]; label: string }[] = [
  { kind: "decision", label: "Decision" },
  { kind: "operator", label: "Operator selected" },
  { kind: "rule", label: "Rule fires" },
  { kind: "wme", label: "WME appears or disappears" },
  { kind: "impasse", label: "Impasse" },
  { kind: "output", label: "Output command" },
  { kind: "input", label: "Input change" },
  { kind: "repeat", label: "Same operator repeated" },
];

/** A breakpoint's title and one-line detail, as the panel lists it. */
export function describe(b: BreakpointCondition): { title: string; detail: string } {
  const depth = (d?: number) => (d && d > 1 ? ` in depth ≥ ${d}` : "");
  switch (b.kind) {
    case "decision":
      return { title: "Decision", detail: `decision = ${b.decision}` };
    case "operator":
      return { title: "Operator selected", detail: `${b.name || "*"}${depth(b.minDepth)}` };
    case "rule":
      return { title: "Rule fires", detail: b.name };
    case "wme":
      return { title: b.disappears ? "WME disappears" : "WME appears", detail: b.pattern };
    case "impasse":
      return { title: "Impasse", detail: `${b.impasse || "any"}${depth(b.minDepth)}` };
    case "output":
      return { title: "Output command", detail: "any output-link command" };
    case "input":
      return { title: "Input change", detail: "anything under the input link" };
    case "repeat":
      return {
        title: `Same operator selected ${b.count} times`,
        detail: `${b.name ? b.name : "any operator"} · name unchanged at its depth`,
      };
  }
}
