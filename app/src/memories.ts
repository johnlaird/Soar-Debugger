// Shapes of the core's memory, learning and statistics answers
// (crates/core/src/memories.rs and session/memory_requests.rs) and the pure
// helpers the Memories layout uses.

import type { DecisionRecord } from "./history";
import type { Wme } from "./state";

export interface Module {
  available: boolean;
  enabled?: boolean;
}

export interface Modules {
  smem: Module & { stats?: [string, string][] };
  epmem: Module & { episodes?: number; stats?: [string, string][] };
  rl: Module;
  chunking: Module & { mode?: string; learned?: number; explain?: boolean; explainAll?: boolean };
}

export type ModuleName = "smem" | "epmem" | "rl" | "chunking";

/** An LTI, or an identifier of an episode. */
export interface MemNode {
  id: string;
  /** `[attr, value]` pairs, in printed order. */
  wmes: [string, string][];
  activation?: number;
}

/** A state's `^smem` or `^epmem` link, with what is under its command and result. */
export interface MemoryLink {
  state: string;
  link: string;
  command: Wme[];
  result: Wme[];
}

export interface SmemReply {
  command: string;
  nodes: MemNode[];
  total: number;
  messages: string[];
  links: MemoryLink[];
}

export interface EpmemReply {
  episodes: number;
  episode?: number | null;
  nodes?: MemNode[] | null;
  links: MemoryLink[];
}

export interface RlValue {
  rule: string;
  value: number;
  updates: number;
}

export interface RlReply {
  values: RlValue[];
  series: { decision: number; values: [string, number][] }[];
}

export interface ChunksReply {
  learned: string[];
  explained: string[];
  /** The kernel can explain chunks (Soar-Rust before 0.1.0 cannot). */
  explain?: boolean;
  explainAll: boolean;
}

export interface Explanation {
  name: string;
  rule: string;
  explained: boolean;
  sections: { title: string; text: string }[];
}

export interface PhaseTimes {
  input: number;
  propose: number;
  decide: number;
  apply: number;
  output: number;
}

export interface Stats {
  decisions: number;
  elaborations: number;
  firings: number;
  wmeChanges: number;
  wmeAdditions: number;
  wmeRemovals: number;
  wmCurrent: number;
  wmMean: number;
  wmMax: number;
  kernelTime: number;
  totalTime: number;
  phases: PhaseTimes;
  productions: number;
  defaultRules: number;
  userRules: number;
  chunks: number;
  justifications: number;
}

export interface RunSummary {
  agent: string;
  savedAt: number;
  label: string;
  sources: string[];
  stats: Stats;
  outcome: string;
  reason: string;
  topRules: [string, number][];
  chunksLearned: number;
  /** Samples taken at each stop (the live answer only, not saved summaries). */
  series?: PerfSample[];
  /**
   * Each decision's live rete tokens, as [decision, count] pairs, where the
   * kernel counts them (Soar-Rust); thinned to at most 2,000, keeping peaks.
   */
  tokens?: [number, number][];
  /** Stretches of decisions, as [first, last], whose tokens were not counted (Fast Execution). */
  tokenGaps?: [number, number][];
}

/** What the kernel's statistics said at a stop. */
export interface PerfSample {
  decision: number;
  /** Kernel CPU time so far, in seconds. */
  kernelTime: number;
  /** Rule firings so far. */
  firings: number;
  /** Bytes in the rete's token memory pool, where the kernel reports it. */
  tokenBytes?: number;
}

/** Changes between successive samples, per decision, at the later sample. */
function perDecision(series: PerfSample[], value: (s: PerfSample) => number): Point[] {
  const out: Point[] = [];
  for (let i = 1; i < series.length; i++) {
    const a = series[i - 1]!;
    const b = series[i]!;
    const d = b.decision - a.decision;
    if (d > 0) out.push({ x: b.decision, y: (value(b) - value(a)) / d });
  }
  return out;
}

/** Kernel msec per decision between stops. */
export function msPerDecisionLine(series: PerfSample[]): Point[] {
  return perDecision(series, (s) => s.kernelTime * 1000);
}

/** Rule firings per decision between stops. */
export function firingsPerStopLine(series: PerfSample[]): Point[] {
  return perDecision(series, (s) => s.firings);
}

/** Token memory (KB) at each stop. */
export function tokenLine(series: PerfSample[]): Point[] {
  return series.filter((s) => s.tokenBytes !== undefined).map((s) => ({ x: s.decision, y: (s.tokenBytes ?? 0) / 1024 }));
}

/** Rete tokens at each decision. */
export function tokenCountLine(tokens: [number, number][]): Point[] {
  return tokens.map(([x, y]) => ({ x, y }));
}

/** Cuts a line where a gap lies between two of its points. */
export function splitAtGaps(points: Point[], gaps: [number, number][]): Point[][] {
  const out: Point[][] = [];
  let g = 0;
  points.forEach((p, i) => {
    const prev = points[i - 1];
    while (g < gaps.length && prev && gaps[g]![1] < prev.x) g++;
    const cut = !prev || (g < gaps.length && gaps[g]![0] > prev.x && gaps[g]![1] < p.x);
    if (cut) out.push([p]);
    else out[out.length - 1]!.push(p);
  });
  return out;
}

export interface Point {
  x: number;
  y: number;
}

/** One line per RL rule, from the samples taken at stops. */
export function rlLines(series: RlReply["series"]): { name: string; points: Point[] }[] {
  const lines = new Map<string, Point[]>();
  for (const s of series) {
    for (const [rule, value] of s.values) {
      let pts = lines.get(rule);
      if (!pts) lines.set(rule, (pts = []));
      pts.push({ x: s.decision, y: value });
    }
  }
  return [...lines.entries()].map(([name, points]) => ({ name, points }));
}

/** Rule firings per decision from the history. */
export function firingsLine(records: DecisionRecord[]): Point[] {
  return records.map((r) => ({ x: r.decision, y: r.firings }));
}

/** Which memories a decision's events used: `smem`, `epmem` or `both`. */
export function memoryKind(events: string[]): string {
  const mods = new Set(events.map((e) => e.split(" ")[0]));
  return mods.size > 1 ? "both" : ([...mods][0] ?? "smem");
}

/** The LTIs a node points to. */
export function ltiLinks(node: MemNode): string[] {
  return node.wmes.map(([, v]) => v).filter((v) => v.startsWith("@"));
}

/** The episode a result points to (`^memory-id N`), if any. */
export function retrievedEpisode(link: MemoryLink): number | null {
  const w = link.result.find((r) => r.attr === "memory-id");
  const n = w ? Number(w.value) : NaN;
  return Number.isFinite(n) ? n : null;
}

/** `(id ^attr value)` lines for WMEs, one identifier per line. */
export function wmeLines(wmes: Wme[]): string[] {
  const byId = new Map<string, string[]>();
  for (const w of wmes) {
    let parts = byId.get(w.id);
    if (!parts) byId.set(w.id, (parts = []));
    parts.push(`^${w.attr} ${w.value}`);
  }
  return [...byId.entries()].map(([id, parts]) => `(${id} ${parts.join(" ")})`);
}

export interface Comparison {
  label: string;
  values: (number | string)[];
  /** Whether the values differ between runs. */
  differs: boolean;
}

/** Rows comparing run summaries, one column per run. */
export function compareRuns(runs: RunSummary[]): Comparison[] {
  const row = (label: string, f: (r: RunSummary) => number | string): Comparison => {
    const values = runs.map(f);
    return { label, values, differs: new Set(values).size > 1 };
  };
  const ms = (s: Stats) => (s.decisions ? Math.round((s.kernelTime * 1000 * 100) / s.decisions) / 100 : 0);
  return [
    row("Outcome", (r) => r.outcome),
    row("Decisions", (r) => r.stats.decisions),
    row("Rule firings", (r) => r.stats.firings),
    row("Elaboration cycles", (r) => r.stats.elaborations),
    row("WME changes", (r) => r.stats.wmeChanges),
    row("WM size, max", (r) => r.stats.wmMax),
    row("Rules", (r) => r.stats.productions),
    row("Chunks learned", (r) => r.chunksLearned),
    row("Kernel time (s)", (r) => r.stats.kernelTime),
    row("msec / decision", (r) => ms(r.stats)),
  ];
}

export function formatTime(seconds: number): string {
  return new Date(seconds * 1000).toLocaleString();
}
