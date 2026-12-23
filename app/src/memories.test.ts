import { describe, expect, it } from "vitest";
import type { DecisionRecord } from "./history";
import {
  compareRuns,
  firingsLine,
  firingsPerStopLine,
  ltiLinks,
  memoryKind,
  msPerDecisionLine,
  retrievedEpisode,
  rlLines,
  tokenCountLine,
  splitAtGaps,
  tokenLine,
  wmeLines,
  type RunSummary,
  type Stats,
} from "./memories";

const rec = (decision: number, extra: Partial<DecisionRecord> = {}): DecisionRecord => ({
  decision,
  traceIndex: 0,
  lines: [],
  firings: 0,
  changes: 0,
  ...extra,
});

describe("memories", () => {
  it("turns RL samples into one line per rule", () => {
    const lines = rlLines([
      { decision: 1, values: [["a", 0], ["b", 1]] },
      { decision: 4, values: [["a", 0.5], ["b", 1]] },
    ]);
    expect(lines.map((l) => l.name)).toEqual(["a", "b"]);
    expect(lines[0]?.points).toEqual([{ x: 1, y: 0 }, { x: 4, y: 0.5 }]);
  });

  it("turns stop samples into msec per decision, firings and token memory", () => {
    const series = [
      { decision: 0, kernelTime: 0, firings: 0, tokenBytes: 32768 },
      { decision: 4, kernelTime: 0.002, firings: 8, tokenBytes: 65536 },
      { decision: 4, kernelTime: 0.002, firings: 8 },
      { decision: 10, kernelTime: 0.005, firings: 20 },
    ];
    expect(msPerDecisionLine(series)).toEqual([{ x: 4, y: 0.5 }, { x: 10, y: 0.5 }]);
    expect(firingsPerStopLine(series)).toEqual([{ x: 4, y: 2 }, { x: 10, y: 2 }]);
    expect(tokenLine(series)).toEqual([{ x: 0, y: 32 }, { x: 4, y: 64 }]);
  });

  it("plots rete tokens at each decision", () => {
    expect(tokenCountLine([[1, 40], [2, 44]])).toEqual([{ x: 1, y: 40 }, { x: 2, y: 44 }]);
    expect(tokenCountLine([])).toEqual([]);
  });

  it("cuts a line at its gaps", () => {
    const at = (...xs: number[]) => xs.map((x) => ({ x, y: 1 }));
    expect(splitAtGaps(at(1, 2, 9, 12, 20), [[3, 8], [13, 19]])).toEqual([at(1, 2), at(9, 12), at(20)]);
    expect(splitAtGaps(at(1, 5), [])).toEqual([at(1, 5)]);
    expect(splitAtGaps([], [[1, 2]])).toEqual([]);
  });

  it("finds firings and memory marks in the history", () => {
    const records = [rec(1, { memory: ["smem query"] }), rec(2), rec(3, { memory: ["smem success", "epmem query"] })];
    expect(firingsLine(records).map((p) => p.x)).toEqual([1, 2, 3]);
    expect(memoryKind(records[0]!.memory!)).toBe("smem");
    expect(memoryKind(records[2]!.memory!)).toBe("both");
  });

  it("follows LTIs, retrieved episodes and prints WMEs", () => {
    expect(ltiLinks({ id: "@2", wmes: [["name", "alpha"], ["next", "@1"]] })).toEqual(["@1"]);
    const wmes = [
      { timetag: 1, id: "R2", attr: "memory-id", value: "5" },
      { timetag: 2, id: "R2", attr: "success", value: "Q1" },
    ];
    expect(retrievedEpisode({ state: "S1", link: "E1", command: [], result: wmes })).toBe(5);
    expect(wmeLines(wmes)).toEqual(["(R2 ^memory-id 5 ^success Q1)"]);
  });

  it("compares runs and marks the rows that differ", () => {
    const stats = { decisions: 10, firings: 20, kernelTime: 0.01 } as Stats;
    const run = (decisions: number): RunSummary => ({
      agent: "a",
      savedAt: 0,
      label: "",
      sources: [],
      stats: { ...stats, decisions },
      outcome: "halted",
      reason: "",
      topRules: [],
      chunksLearned: 0,
    });
    const rows = compareRuns([run(10), run(12)]);
    expect(rows.find((r) => r.label === "Decisions")).toEqual({ label: "Decisions", values: [10, 12], differs: true });
    expect(rows.find((r) => r.label === "Outcome")?.differs).toBe(false);
    expect(rows.find((r) => r.label === "msec / decision")?.values).toEqual([1, 0.83]);
  });
});
