import { describe, expect, it } from "vitest";
import { describe as describeBp, spans, type DecisionRecord } from "./history";
import { tickValues } from "./Timeline";

const rec = (decision: number, lines: DecisionRecord["lines"]): DecisionRecord => ({
  decision,
  traceIndex: decision,
  lines,
  firings: 1,
  changes: 1,
});

describe("timeline bars", () => {
  it("ends operators and substates when a line at their depth or above comes, and an operator when a state no-change or tie starts under it", () => {
    const bars = spans(
      [{ id: "S1", depth: 1, operator: { id: "O1", name: "go-to" } }],
      [
        rec(11, [{ depth: 1, kind: "operator", id: "O2", name: "cook-egg" }]),
        rec(12, [{ depth: 2, kind: "state", id: "S2", name: "operator no-change" }]),
        rec(13, [{ depth: 2, kind: "operator", id: "O3", name: "open" }]),
        rec(15, [{ depth: 3, kind: "state", id: "S3", name: "state no-change" }]),
        rec(17, [{ depth: 2, kind: "operator", id: "O4", name: "put" }]),
        rec(19, [{ depth: 1, kind: "operator", id: "O5", name: "eat" }]),
      ],
      10,
      20,
    );
    const show = bars.map((b) => `${b.depth} ${b.label} ${b.start}-${b.end}`);
    expect(show).toEqual([
      "1 go-to 10-11",
      "1 cook-egg 11-19",
      "2 operator no-change 12-19",
      "2 open 13-15",
      "3 state no-change 15-17",
      "2 put 17-19",
      "1 eat 19-21",
    ]);
  });

  it("describes breakpoints and picks round ticks", () => {
    expect(describeBp({ kind: "repeat", count: 10 }).title).toBe("Same operator selected 10 times");
    expect(describeBp({ kind: "operator", name: "put", minDepth: 3 }).detail).toBe("put in depth ≥ 3");
    expect(tickValues(2350, 2493, 5)).toEqual([2350, 2400, 2450]);
  });
});
