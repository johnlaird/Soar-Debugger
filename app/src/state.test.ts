import { describe, expect, it } from "vitest";
import { WmIndex, desiredsOf, matchPattern, parsePattern, type WmView } from "./state";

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

describe("desireds", () => {
  /** An index of `S1 desireds D1` lines, one WME each. */
  const index = (text: string) =>
    new WmIndex({
      decision: 1,
      stack: [{ id: "S1", depth: 1 }],
      wmes: text
        .trim()
        .split("\n")
        .map((line, i) => {
          const [id, attr, ...value] = line.trim().split(" ");
          return { timetag: i + 1, id: id!, attr: attr!, value: value.join(" ") };
        }),
      added: [],
      removed: [],
    });

  it("reads the library's desireds with their marks and forms", () => {
    const [group, ...rest] = desiredsOf(
      index(`S1 desireds D1
        D1 desired D2
        D1 desired D3
        D1 desired D4
        D1 desired D5
        D1 achieved D2
        D1 unachieved D3
        D1 unachieved D4
        D1 standing true
        D2 on R1
        R1 argument1 A1
        R1 argument2 A2
        A1 object-handle b1
        A2 object-handle |the table|
        D3 object B1
        B1 object-handle mug1
        B1 anchored true
        B1 clean true
        D3 disjunction D4
        D4 holding-object B2
        B2 object-handle none
        D5 object B3
        B3 object-handle egg
        B3 anchored true`),
      "S1",
    );
    expect(rest).toEqual([]);
    expect(group).toMatchObject({ id: "D1", kind: "desireds", standing: true, outcome: undefined });
    expect(group!.desireds).toEqual([
      { id: "D2", status: "achieved", text: "on(b1, the table)", alternatives: [] },
      { id: "D3", status: "unachieved", text: "mug1: clean true", alternatives: ["D4"] },
      { id: "D4", status: "unachieved", text: "holding none", alternatives: [] },
      { id: "D5", status: "unmarked", text: "egg: anchored", alternatives: [] },
    ]);
  });

  it("keeps termination desireds apart", () => {
    const groups = desiredsOf(
      index("S1 desireds D1\nS1 termination-desireds T1\nD1 desired D2\nT1 desired T2\nT1 achieved T2\nS1 failure D1"),
      "S1",
    );
    expect(groups.map((g) => [g.kind, g.outcome, g.desireds[0]?.status])).toEqual([
      ["desireds", "failed", "unmarked"],
      ["termination-desireds", undefined, "achieved"],
    ]);
  });

  it("reads the selection space's ^desired, marked by the state's ^success or ^failure", () => {
    const wm = "S1 desired D1\nD1 jug J1\nJ1 volume 3\nJ1 contents 1";
    const status = (extra: string) => desiredsOf(index(wm + extra), "S1")[0]!.desireds[0];
    expect(status("")).toEqual({ id: "D1", status: "unachieved", text: "jug (contents 1, volume 3)", alternatives: [] });
    expect(status("\nS1 success D1")?.status).toBe("achieved");
    expect(status("\nS1 failure D1")?.status).toBe("failed");
    expect(desiredsOf(index("S1 superstate nil"), "S1")).toEqual([]);
  });

  it("stops at structures that point back to themselves", () => {
    const text = desiredsOf(index("S1 desired D1\nD1 next N1\nN1 back D1\nN1 self N1"), "S1")[0]!.desireds[0]!.text;
    expect(text).toBe("next (back D1, self N1)");
  });
});
