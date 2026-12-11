import { describe, expect, it } from "vitest";
import { commonPrefix, highlight, isStopCommand, matchBracket, openBrackets, tokenize } from "./soarText";

describe("soarText", () => {
  it("finds identifiers and file locations in trace lines", () => {
    expect(tokenize("=>WM: (16: S1 ^operator O1 +)")).toEqual([
      { kind: "text", text: "=>WM: (16: " },
      { kind: "id", text: "S1" },
      { kind: "text", text: " ^operator " },
      { kind: "id", text: "O1" },
      { kind: "text", text: " +)" },
    ]);
    expect(tokenize("Firing water-jug*S2")).toEqual([{ kind: "text", text: "Firing water-jug*S2" }]);
    expect(tokenize("\t/tmp/agents/bad.soar:6")).toEqual([
      { kind: "text", text: "\t" },
      { kind: "file", text: "/tmp/agents/bad.soar:6", path: "/tmp/agents/bad.soar", line: 6 },
    ]);
  });

  it("counts open brackets outside strings and comments", () => {
    expect(openBrackets("sp {a (state <s>)")).toBe(1);
    expect(openBrackets("sp {a (state <s>) --> (write |{(|)}")).toBe(0);
    expect(openBrackets("# {\nprint s1")).toBe(0);
  });

  it("matches brackets around the caret", () => {
    const text = "sp {a (x)}";
    expect(matchBracket(text, 4)).toEqual([3, 9]);
    expect(matchBracket(text, 9)).toEqual([6, 8]);
    expect(matchBracket(text, 2)).toBeNull();
  });

  it("highlights Soar syntax", () => {
    const spans = highlight("(<s> ^name x) --> # done", [0, 12]);
    expect(spans.map((s) => s.cls ?? "")).toEqual([
      "hl-bracket hl-match",
      "hl-variable",
      "",
      "hl-attribute",
      "",
      "hl-bracket hl-match",
      "",
      "hl-arrow",
      "",
      "hl-comment",
    ]);
  });

  it("finds common prefixes and stop commands", () => {
    expect(commonPrefix(["water-jug*apply", "water-jug*propose"])).toBe("water-jug*");
    expect(commonPrefix([])).toBe("");
    expect(isStopCommand("stop-soar")).toBe(true);
    expect(isStopCommand("print stop")).toBe(false);
  });
});
