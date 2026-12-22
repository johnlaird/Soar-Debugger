import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS, normalizeSettings } from "./settings";
import { WmIndex } from "./state";
import { openToDepth } from "./StateViews";

describe("settings", () => {
  it("replaces missing or invalid entries with the defaults", () => {
    expect(normalizeSettings({})).toEqual(DEFAULT_SETTINGS);
    expect(
      normalizeSettings({ startupWatch: 9, printDepth: "3", alsoShow: ["print", "nonsense"], fold: { phases: true, firings: 1 } }),
    ).toEqual({ ...DEFAULT_SETTINGS, alsoShow: ["print"], fold: { ...DEFAULT_SETTINGS.fold, phases: true } });
    expect(normalizeSettings({ startupWatch: 0, printDepth: 4 })).toMatchObject({ startupWatch: 0, printDepth: 4 });
  });
});

describe("openToDepth", () => {
  const index = new WmIndex({
    decision: 1,
    stack: [{ id: "S1", depth: 1 }],
    added: [],
    removed: [],
    wmes: [
      { timetag: 1, id: "S1", attr: "a", value: "A1" },
      { timetag: 2, id: "S1", attr: "b", value: "A1" },
      { timetag: 3, id: "S1", attr: "name", value: "top" },
      { timetag: 4, id: "A1", attr: "next", value: "B1" },
      { timetag: 5, id: "A1", attr: "up", value: "S1" },
      { timetag: 6, id: "B1", attr: "v", value: "1" },
    ],
  });
  it("opens each identifier once, down to the print depth", () => {
    expect([...openToDepth(index, "S1", 1)]).toEqual([]);
    expect([...openToDepth(index, "S1", 2)]).toEqual(["S1|1"]);
    expect([...openToDepth(index, "S1", 6)]).toEqual(["S1|1", "S1.A1|4"]);
    // A filter hides ^a, so A1 opens where it shows.
    expect([...openToDepth(index, "S1", 2, "^b")]).toEqual(["S1|2"]);
  });
});
