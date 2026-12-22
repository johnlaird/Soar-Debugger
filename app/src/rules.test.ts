import { startAdvice } from "./ConnectPanel";
import { splitRuleName } from "./links";
import { describe, expect, it } from "vitest";
import { alignMatch, shownMatches, filterRules, firingsByDecision, groupByFile, lineDiff, matchSummary, namedVariables, type Matches, type RuleInfo } from "./rules";

const rules: RuleInfo[] = [
  { name: "a*propose*x", kind: "user", role: "propose", file: "/p/a.soar", line: 9, firings: 3 },
  { name: "a*apply*x", kind: "user", role: "apply", file: "/p/a.soar", line: 2, firings: 0 },
  { name: "typed", kind: "user", role: "other", firings: 0 },
  { name: "chunk-1*d2", kind: "chunk", role: "chunk", firings: 1 },
  { name: "sel*elaborate", kind: "default", role: "elaborate", file: "/lib/sel.soar", line: 1, firings: 0 },
];

describe("rules", () => {
  it("filters by name, role and never fired", () => {
    expect(filterRules(rules, { text: "A*", roles: [], neverFired: false }).map((r) => r.name)).toEqual(["a*propose*x", "a*apply*x"]);
    expect(filterRules(rules, { text: "", roles: ["apply", "chunk"], neverFired: false })).toHaveLength(2);
    expect(filterRules(rules, { text: "", roles: [], neverFired: true })).toHaveLength(3);
  });

  it("groups by file, in line order, with typed and learned rules last", () => {
    const g = groupByFile(rules);
    expect(g.map((x) => x.label)).toEqual(["a.soar", "sel.soar", "Typed at the prompt", "Learned rules"]);
    expect(g[0]?.rules.map((r) => r.name)).toEqual(["a*apply*x", "a*propose*x"]);
    expect(g[1]?.defaults).toBe(true);
  });

  it("says where a rule stops matching", () => {
    const m: Matches = {
      complete: 0,
      matched: 1,
      total: 3,
      instantiations: [],
      conditions: [
        { kind: "condition", text: "(state <s>)", count: 1, depth: 0 },
        { kind: "nccStart", text: "-{", depth: 0, negated: true },
        { kind: "condition", text: "(<s> ^a b)", count: 0, failing: true, depth: 1 },
        { kind: "nccEnd", text: "}", count: 0, failing: true, depth: 0, negated: true },
        { kind: "condition", text: "(<s> ^c d)", depth: 0 },
      ],
    };
    expect(matchSummary(m)).toBe("Does not match: condition 2 is blocked: working memory has what it tests for.");
    expect(matchSummary({ ...m, complete: 2 })).toBe("Matches now: 2 instantiations.");
  });

  it("lines a match's WMEs up with the conditions", () => {
    const w = (id: string, attr: string, value: string, timetag: number) => ({ id, attr, value, timetag });
    const m: Matches = {
      complete: 0,
      matched: 2,
      total: 3,
      instantiations: [],
      conditions: [
        { kind: "condition", text: "(state <s> ^jug <j>)", count: 2, depth: 0 },
        { kind: "condition", text: "(<s> -^done)", count: 2, depth: 0, negated: true },
        {
          kind: "condition",
          text: "(<j> ^empty 0)",
          count: 0,
          failing: true,
          depth: 0,
          left: [[w("S1", "jug", "J1", 5)], [w("S1", "jug", "J2", 6)]],
        },
      ],
    };
    const shown = shownMatches(m);
    expect(shown.complete).toBe(false);
    expect(shown.tokens).toHaveLength(2);
    const rows = alignMatch(m, shown.tokens[1]!, shown.failing)!;
    expect(rows.map((r) => [r.wme?.value, r.failing ?? false])).toEqual([
      ["J2", false],
      [undefined, false],
      [undefined, true],
    ]);
    const complete = { ...m, complete: 1, instantiations: [{ wmes: [w("S1", "jug", "J1", 5), w("J1", "empty", "0", 7)], bindings: {} }] };
    expect(shownMatches(complete).complete).toBe(true);
    expect(alignMatch(complete, complete.instantiations[0]!.wmes)!.map((r) => r.wme?.timetag)).toEqual([5, undefined, 7]);
    expect(alignMatch(complete, [])).toBeNull();
  });

  it("hides Soar's own variables and counts firings per decision", () => {
    expect(namedVariables([{ wmes: [], bindings: { "<s>": "S1", "<a*1>": "x" } }])).toEqual(["<s>"]);
    expect(
      firingsByDecision([
        { decision: 1, index: 4, depth: 1 },
        { decision: 1, index: 9, depth: 2 },
        { decision: 5, index: 20, depth: 1 },
      ]),
    ).toEqual([
      { decision: 1, count: 2, index: 4 },
      { decision: 5, count: 1, index: 20 },
    ]);
  });

  it("finds the lines an edit changes", () => {
    const before = "sp {r\n   (state <s> ^a 1)\n-->\n   (halt)}\n";
    const after = "sp {r\n   (state <s> ^a 1)\n-->\n   (write |x|)\n   (halt)}";
    expect(lineDiff(before, after).filter((l) => l.kind !== "same")).toEqual([{ kind: "add", text: "   (write |x|)" }]);
    expect(lineDiff("a\nb\nc", "a\nc").map((l) => l.kind)).toEqual(["same", "del", "same"]);
    expect(lineDiff("a", "a  ").every((l) => l.kind === "same")).toBe(true);
  });

  it("splits a rule name before its last part", () => {
    expect(splitRuleName("evaluate-operator*elaborate*state")).toEqual(["evaluate-operator*elaborate*", "state"]);
    expect(splitRuleName("plain")).toEqual(["", "plain"]);
    expect(splitRuleName("ends*")).toEqual(["", "ends*"]);
  });

  it("explains the start failures a newcomer meets", () => {
    expect(startAdvice("could not start soar: No such file or directory (os error 2)")).toMatch(/not found/);
    expect(startAdvice("Connection refused (os error 111)")).toMatch(/listening/);
    expect(startAdvice("something else")).toBeNull();
  });
});
