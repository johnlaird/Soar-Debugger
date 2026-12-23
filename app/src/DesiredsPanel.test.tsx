// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { useState } from "react";
import { DesiredsPanel, GoalStack } from "./StateViews";
import { WmIndex, type Selection, type WmView } from "./state";

afterEach(cleanup);

const wme = (timetag: number, id: string, attr: string, value: string) => ({ timetag, id, attr, value });

/** S1 and S3 have desireds; S5 and S7 (below S3) have none. */
function view(depth: number): WmView {
  return {
    decision: depth,
    stack: ["S1", "S3", "S5", "S7"].slice(0, depth).map((id, i) => ({ id, depth: i + 1 })),
    wmes: [
      wme(1, "S1", "desireds", "D1"),
      wme(2, "D1", "desired", "D2"),
      wme(3, "D1", "achieved", "D2"),
      wme(4, "D2", "goal-met", "true"),
      ...(depth > 1 ? [wme(5, "S3", "desireds", "E1"), wme(6, "E1", "desired", "E2"), wme(7, "E1", "unachieved", "E2")] : []),
    ],
    added: [],
    removed: [],
  };
}

function Both({ depth }: { depth: number }) {
  const [selection, setSelection] = useState<Selection>({});
  const [index, setIndex] = useState({ depth, wm: new WmIndex(view(depth)) });
  if (index.depth !== depth) setIndex({ depth, wm: new WmIndex(view(depth)) });
  return (
    <>
      <GoalStack index={index.wm} selection={selection} onSelect={setSelection} onLocate={() => {}} />
      <DesiredsPanel index={index.wm} selection={selection} onSelect={setSelection} />
      <button onClick={() => setSelection({})}>other agent</button>
    </>
  );
}

const heading = () => screen.getByRole("region", { name: "Desireds" }).querySelector("h2")!.textContent;
const clickState = (id: string) =>
  fireEvent.click([...screen.getByRole("region", { name: "State stack" }).querySelectorAll("a.id")].find((a) => a.textContent === id)!);

describe("desireds panel", () => {
  it("follows the lowest state until another is clicked", () => {
    const { rerender } = render(<Both depth={1} />);
    expect(heading()).toContain("of S1 · 1 of 1 achieved");
    rerender(<Both depth={2} />);
    expect(heading()).toContain("of S3 · 0 of 1 achieved");
    clickState("S1");
    expect(heading()).toContain("of S1");
    // It stays on S1 while the stack changes and other identifiers are selected.
    rerender(<Both depth={3} />);
    fireEvent.click(screen.getByText("D2"));
    expect(heading()).toContain("of S1");
    fireEvent.click(screen.getByRole("button", { name: "lowest" }));
    // S5, the lowest, has none: the lowest that has some is shown.
    expect(heading()).toContain("of S3");
    expect(screen.getByText("The lowest state, S5, has none.")).toBeTruthy();
  });

  it("says when a clicked state has no desireds, and points to the nearest one with some", () => {
    render(<Both depth={4} />);
    clickState("S5");
    const panel = screen.getByRole("region", { name: "Desireds" });
    expect(panel.textContent).toContain("S5 has no desireds.");
    fireEvent.click(panel.querySelector("a.id")!);
    expect(heading()).toContain("of S3");
  });

  it("goes back to the lowest state when the clicked one is gone or the agent changes", () => {
    const { rerender } = render(<Both depth={3} />);
    clickState("S3");
    expect(heading()).toContain("of S3");
    rerender(<Both depth={1} />);
    expect(heading()).toContain("of S1");
    rerender(<Both depth={3} />);
    clickState("S1");
    fireEvent.click(screen.getByText("other agent"));
    expect(heading()).toContain("of S3");
  });
});
