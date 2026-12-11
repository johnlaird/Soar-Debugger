import { describe, expect, it } from "vitest";
import { WmIndex, matchPattern, parsePattern, type WmView } from "./state";

const view: WmView = {
  decision: 4,
  since: 3,
  stack: [
    { id: "S1", depth: 1, operator: { id: "O2", name: "fill" } },
    { id: "S2", depth: 2, impasse: "state no-change" },
  ],
  wmes: [
    { timetag: 1, id: "S1", attr: "desired", value: "D1" },
    { timetag: 2, id: "D1", attr: "jug", value: "J1" },
    { timetag: 3, id: "J1", attr: "contents", value: "1" },
    { timetag: 4, id: "S1", attr: "operator", value: "O2", acceptable: true },
    { timetag: 5, id: "S2", attr: "superstate", value: "S1" },
    { timetag: 6, id: "S2", attr: "desired", value: "D1" },
  ],
  added: [5, 6],
  removed: [{ timetag: 9, id: "S1", attr: "jug", value: "J9" }],
};

describe("working memory index", () => {
  it("indexes children, removals and the stack", () => {
    const ix = new WmIndex(view);
    expect(ix.children("S1").map((w) => w.attr)).toEqual(["desired", "operator"]);
    expect(ix.removed("S1")[0]?.value).toBe("J9");
    expect(ix.bottomState()).toBe("S2");
    expect(ix.stateOfOperator("O2")).toBe("S1");
    expect(ix.added.has(6)).toBe(true);
  });

  it("finds WMEs by pattern, following attribute paths", () => {
    const ix = new WmIndex(view);
    const p = parsePattern("(<s> ^desired.jug <j>)");
    expect(p).toEqual({ id: "<s>", path: ["desired", "jug"], value: "<j>" });
    const hits = matchPattern(ix, p!);
    expect(hits.map((h) => h.root).sort()).toEqual(["S1", "S2"]);
    expect(matchPattern(ix, parsePattern("(S1 ^desired D1)")!)).toHaveLength(1);
    expect(matchPattern(ix, parsePattern("(* ^contents 2)")!)).toHaveLength(0);
    // Acceptable preferences are not WMEs.
    expect(matchPattern(ix, parsePattern("(S1 ^operator *)")!)).toHaveLength(0);
    expect(parsePattern("S1 ^x")).toBeNull();
  });
});
