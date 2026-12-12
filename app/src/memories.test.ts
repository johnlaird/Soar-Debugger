import { describe, expect, it } from "vitest";
import type { DecisionRecord } from "./history";
import { compareRuns, firingsLine, ltiLinks, memoryKind, retrievedEpisode, rlLines, wmeLines, wmSizeLine, type RunSummary, type Stats } from "./memories";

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

  it("finds WM sizes and memory marks in the history", () => {
    const records = [rec(1, { wmSize: 10, memory: ["smem query"] }), rec(2), rec(3, { wmSize: 12, memory: ["smem success", "epmem query"] })];
    expect(wmSizeLine(records)).toEqual([{ x: 1, y: 10 }, { x: 3, y: 12 }]);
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
