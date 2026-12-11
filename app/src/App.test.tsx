import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { App } from "./App";
import type { DapEvent, Message, Request, TraceRow, Transport, ViewSpec } from "./protocol";

afterEach(cleanup);
beforeEach(() => localStorage.clear());

interface FakeCore extends Transport {
  requests: Request[];
  emit(event: string, body?: Record<string, unknown>): void;
}

// A transport that answers like the core attached to its fake kernel, with
// a simple trace: commands own their output; folding toggles hide children.
function fakeCore(): FakeCore {
  let seq = 1;
  let decisions = 0;
  let listener: ((e: DapEvent) => void) | undefined;
  const records: TraceRow[] = [];
  const push = (kind: TraceRow["kind"], text: string, parent?: number) => {
    const index = records.length;
    records.push({ index, kind, text, decision: decisions, depth: 1, level: parent === undefined ? 0 : 1, parent });
    return index;
  };
  const event = (name: string, body?: Record<string, unknown>): DapEvent => ({
    type: "event",
    seq: seq++,
    event: name,
    body,
  });
  const core: FakeCore = {
    requests: [],
    emit(name, body) {
      listener?.(event(name, body));
    },
    listen(onEvent) {
      listener = onEvent;
      return () => {
        listener = undefined;
      };
    },
    async send(req: Request): Promise<Message[]> {
      core.requests.push(req);
      const args = (req.arguments ?? {}) as Record<string, unknown>;
      const ok = (body?: Record<string, unknown>): Message => ({
        type: "response",
        seq: seq++,
        request_seq: req.seq,
        success: true,
        command: req.command,
        body,
      });
      switch (req.command) {
        case "initialize":
          return [ok({ soar: { coreVersion: "0.1.0", kernel: null } })];
        case "attach":
          return [ok({ soar: { kernel: "Fake kernel", threads: [{ id: 1, name: "soar1" }] } })];
        case "threads":
          return [ok({ threads: [{ id: 1, name: "soar1" }] })];
        case "evaluate": {
          const expression = args.expression as string;
          if (args.context === "repl") {
            const c = push("command", expression);
            push("output", `fake: ${expression}`, c);
          }
          return [ok({ result: `fake: ${expression}`, soar: { isError: false } })];
        }
        case "next": {
          decisions += 1;
          push("decision", `O: O${decisions} (wait)`);
          setTimeout(() => {
            core.emit("continued", { threadId: 1 });
            core.emit("soar/traceChanged", { threadId: 1, length: records.length });
            core.emit("stopped", { reason: "step", soar: { decisions: { "1": decisions } } });
          }, 0);
          return [ok()];
        }
        case "soar/trace": {
          const view = (args.view ?? { kinds: [], fold: { toggled: [] } }) as ViewSpec;
          const folded = new Set(view.fold.toggled);
          const rows = records
            .filter((r) => r.parent === undefined || !folded.has(r.parent))
            .map((r) => {
              const children = records.filter((c) => c.parent === r.index).length;
              return {
                ...r,
                foldable: children > 0 || undefined,
                hidden: folded.has(r.index) ? children : undefined,
              };
            });
          const count = (args.count as number | undefined) ?? 200;
          const start = (args.start as number | undefined) ?? Math.max(0, rows.length - count);
          return [
            ok({
              total: rows.length,
              length: records.length,
              decision: decisions,
              start,
              rows: rows.slice(start, start + count),
            }),
          ];
        }
        case "soar/traceSearch": {
          const query = args.query as string;
          const hits = records.filter((r) => r.text.includes(query));
          const index = hits[0]?.index ?? null;
          return [ok({ index, ordinal: hits.length ? 1 : 0, total: hits.length, unfold: [], row: index })];
        }
        case "soar/state": {
          const op = decisions > 0 ? [{ timetag: 100 + decisions, id: "S1", attr: "operator", value: `O${decisions}` }, { timetag: 200 + decisions, id: `O${decisions}`, attr: "name", value: "wait" }] : [];
          return [
            ok({
              decision: decisions,
              since: decisions > 0 ? decisions - 1 : undefined,
              stack: [{ id: "S1", depth: 1, operator: decisions > 0 ? { id: `O${decisions}`, name: "wait" } : undefined }],
              wmes: [
                { timetag: 1, id: "S1", attr: "io", value: "I1" },
                { timetag: 2, id: "S1", attr: "type", value: "state" },
                { timetag: 3, id: "I1", attr: "output-link", value: "I3" },
                { timetag: 4, id: "S1", attr: "desired", value: "D1" },
                { timetag: 5, id: "D1", attr: "achieved", value: "yes" },
                ...op,
              ],
              added: decisions > 0 ? [100 + decisions, 200 + decisions] : [],
              removed: decisions > 1 ? [{ timetag: 99 + decisions, id: "S1", attr: "operator", value: `O${decisions - 1}` }] : [],
            }),
          ];
        }
        case "soar/preferences":
          return [
            ok({
              state: args.state,
              candidates: decisions > 0 ? [{ id: `O${decisions}`, name: "wait", preferences: [{ kind: "acceptables", value: "+", support: "I", rule: "fake*propose*wait" }] }] : [],
            }),
          ];
        case "soar/wmeSupport":
          return [ok({ id: args.id, support: [{ id: "S1", attr: "desired", value: "D1", support: "O", rule: "fake*apply*init" }] })];
        case "soar/taskPanel":
          return [ok({ sections: [{ label: "Desireds", items: [{ state: "S1", value: "D1", summary: "^achieved yes", marks: ["achieved"] }] }] })];
        case "soar/rules":
          return [
            ok({
              rules: [
                { name: "wj*propose*fill", kind: "user", role: "propose", file: "/agents/wj.soar", line: 3, firings: 2 },
                { name: "wj*detect*goal", kind: "user", role: "other", file: "/agents/wj.soar", line: 12, firings: 0 },
                { name: "selection*elaborate*x", kind: "default", role: "elaborate", file: "/lib/selection.soar", line: 1, firings: 1 },
              ],
            }),
          ];
        case "soar/rule": {
          const failing = args.name === "wj*detect*goal";
          return [
            ok({
              name: args.name,
              text: `sp {${args.name as string}\n    (state <s> ^jug <j>)\n    -->\n    (halt)\n}`,
              file: "/agents/wj.soar",
              line: failing ? 12 : 3,
              source: `sp {${args.name as string}\n   (state <s> ^jug <j>)\n-->\n   (halt)}`,
              firings: failing ? 0 : 2,
              breakpoint: false,
              history: failing ? [] : [{ decision: 1, index: 0, depth: 1 }, { decision: 3, index: 1, depth: 1 }],
              matches: failing
                ? {
                    complete: 0,
                    matched: 1,
                    total: 2,
                    instantiations: [],
                    conditions: [
                      { kind: "condition", text: "(state <s> ^jug <j>)", count: 2, depth: 0 },
                      {
                        kind: "condition",
                        text: "(<j> ^contents 1)",
                        count: 0,
                        failing: true,
                        depth: 0,
                        right: [{ timetag: 40, id: "J2", attr: "contents", value: "0" }],
                      },
                    ],
                  }
                : {
                    complete: 1,
                    matched: 1,
                    total: 1,
                    conditions: [{ kind: "condition", text: "(state <s> ^jug <j>)", count: 1, depth: 0 }],
                    instantiations: [{ wmes: [{ timetag: 9, id: "S1", attr: "jug", value: "J1" }], bindings: { "<s>": "S1", "<j>": "J1", "<e*1>": "5" } }],
                  },
            }),
          ];
        }
        case "soar/whyNot":
          return [
            ok({
              pattern: args.pattern,
              inMemory: [],
              more: 0,
              candidates: [{ rule: "wj*apply*fill", action: "(<j> ^contents <v>)", exact: false, matched: 1, total: 3, complete: 0, failing: "(<s> ^operator <o>)" }],
            }),
          ];
        case "soar/ruleEdit":
          return [ok({ name: "wj*detect*goal", output: "#*", written: args.writeToFile ? "/agents/wj.soar" : null })];
        case "completions": {
          const text = (args.text as string).slice(0, (args.column as number) - 1);
          const commands = ["matches", "print", "run"].filter((c) => c.startsWith(text));
          return [ok({ targets: commands.map((label) => ({ label, start: 0, length: text.length })) })];
        }
        default:
          return [ok()];
      }
    },
  };
  return core;
}

async function attached() {
  const core = fakeCore();
  render(<App transport={core} />);
  fireEvent.click(await screen.findByText("Use the demo kernel"));
  await screen.findByText(/Fake kernel/);
  return core;
}

function prompt() {
  return screen.getByLabelText("soar1>") as HTMLTextAreaElement;
}

function type(text: string) {
  fireEvent.change(prompt(), { target: { value: text, selectionStart: text.length } });
}

function evaluated(core: FakeCore) {
  return core.requests
    .filter((r) => r.command === "evaluate")
    .map((r) => (r.arguments as { expression: string }).expression);
}

describe("App", () => {
  it("offers to connect, then shows the kernel", async () => {
    await attached();
    expect(screen.getByText(/Stopped · Fake kernel · core 0.1.0/)).toBeTruthy();
  });

  it("reports when there is no core", async () => {
    const offline: Transport = {
      send: async () => {
        throw new Error("not connected");
      },
      listen: () => () => {},
    };
    render(<App transport={offline} />);
    expect(await screen.findByText(/Not connected/)).toBeTruthy();
  });

  it("sends a typed command and shows its output in the trace", async () => {
    const core = await attached();
    type("print s1");
    fireEvent.keyDown(prompt(), { key: "Enter" });
    expect(await screen.findByText("fake: print s1")).toBeTruthy();
    expect(evaluated(core)).toEqual(["print s1"]);
  });

  it("steps a decision and updates the counter", async () => {
    await attached();
    fireEvent.click(screen.getByText("Step decision"));
    await waitFor(() => expect(screen.getByText("Decision 1")).toBeTruthy());
    expect((await screen.findAllByText("O1")).length).toBeGreaterThan(0);
  });

  it("keeps an unfinished sp open for more lines", async () => {
    const core = await attached();
    type("sp {test (state <s> ^superstate nil)");
    fireEvent.keyDown(prompt(), { key: "Enter" });
    expect(evaluated(core)).toEqual([]);
    type("sp {test (state <s> ^superstate nil) --> (write hi)}");
    fireEvent.keyDown(prompt(), { key: "Enter" });
    await waitFor(() => expect(evaluated(core)).toHaveLength(1));
  });

  it("recalls history with the up arrow", async () => {
    await attached();
    type("print s1");
    fireEvent.keyDown(prompt(), { key: "Enter" });
    await screen.findByText("fake: print s1");
    fireEvent.keyDown(prompt(), { key: "ArrowUp" });
    expect(prompt().value).toBe("print s1");
    expect(JSON.parse(localStorage.getItem("soar-debugger.history")!)).toEqual(["print s1"]);
  });

  it("completes a command with Tab", async () => {
    await attached();
    type("ma");
    fireEvent.keyDown(prompt(), { key: "Tab" });
    await waitFor(() => expect(prompt().value).toBe("matches "));
  });

  it("queues commands typed during a run until it stops", async () => {
    const core = await attached();
    act(() => core.emit("continued", { threadId: 1 }));
    await screen.findByText(/Running/);
    type("print s1");
    fireEvent.keyDown(prompt(), { key: "Enter" });
    expect(await screen.findByText("1 queued")).toBeTruthy();
    expect(evaluated(core)).toEqual([]);
    act(() => core.emit("stopped", { reason: "pause", soar: { decisions: { "1": 5 } } }));
    await waitFor(() => expect(evaluated(core)).toEqual(["print s1"]));
    expect(screen.getByText("Decision 5")).toBeTruthy();
  });

  it("folds a command's output", async () => {
    const core = await attached();
    type("print s1");
    fireEvent.keyDown(prompt(), { key: "Enter" });
    await screen.findByText("fake: print s1");
    fireEvent.click(screen.getByLabelText("Fold line"));
    await waitFor(() => expect(screen.queryByText("fake: print s1")).toBeNull());
    const last = core.requests.filter((r) => r.command === "soar/trace").at(-1);
    expect((last?.arguments as { view: ViewSpec }).view.fold.toggled).toEqual([0]);
  });

  it("searches the trace", async () => {
    await attached();
    type("print s1");
    fireEvent.keyDown(prompt(), { key: "Enter" });
    await screen.findByText("fake: print s1");
    fireEvent.change(screen.getByLabelText("Search trace"), { target: { value: "fake" } });
    fireEvent.submit(screen.getByLabelText("Search trace").closest("form")!);
    expect(await screen.findByText("1 of 1")).toBeTruthy();
  });

  it("shows the goal stack, task panel and working memory with change marks", async () => {
    const core = await attached();
    const stack = await screen.findByRole("region", { name: "Goal stack" });
    await waitFor(() => expect(stack.textContent).toContain("S1"));
    const task = screen.getByRole("region", { name: "Task panel" });
    await waitFor(() => expect(task.textContent).toContain("achieved"));
    fireEvent.click(screen.getByRole("button", { name: "Step decision" }));
    await waitFor(() => expect(stack.textContent).toContain("O1 (wait)"));
    const inspector = screen.getByRole("region", { name: "Inspector" });
    await waitFor(() => expect(inspector.querySelector(".wme.added")?.textContent).toContain("^operator"));
    // Support of the root's WMEs, from soar/wmeSupport.
    await waitFor(() => expect(inspector.querySelector(".support-o")).not.toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Step decision" }));
    await waitFor(() => expect(inspector.querySelector(".wme.removed")?.textContent).toContain("O1"));
    expect(core.requests.some((r) => r.command === "soar/state")).toBe(true);
  });

  it("links the selection: an operator opens its preferences; a pattern finds WMEs", async () => {
    await attached();
    fireEvent.click(screen.getByRole("button", { name: "Step decision" }));
    const stack = await screen.findByRole("region", { name: "Goal stack" });
    await waitFor(() => expect(stack.textContent).toContain("O1"));
    fireEvent.click(within(stack).getByText("O1"));
    const inspector = screen.getByRole("region", { name: "Inspector" });
    await waitFor(() => expect(inspector.textContent).toContain("fake*propose*wait"));
    fireEvent.click(within(inspector).getByRole("tab", { name: "Working memory" }));
    fireEvent.change(within(inspector).getByLabelText("WME pattern"), { target: { value: "(<s> ^desired.achieved <a>)" } });
    fireEvent.click(within(inspector).getByText("Find"));
    expect(inspector.textContent).toContain("1 matching WMEs");
    // Clicking an identifier selects it everywhere: the inspector roots there.
    fireEvent.click(within(stack).getByText("S1"));
    await waitFor(() => expect(inspector.querySelector(".wm-tools .id")?.textContent).toBe("S1"));
  });

  it("browses rules, shows the failing condition, why-not and edits a rule", async () => {
    const core = await attached();
    fireEvent.click(screen.getByRole("tab", { name: "Rules" }));
    const browser = await screen.findByRole("region", { name: "Rule browser" });
    await waitFor(() => expect(browser.textContent).toContain("3 rules · 2 files"));
    expect(browser.textContent).toContain("selection.soar (default rules)");
    // Filter to rules that never fired.
    fireEvent.click(within(browser).getByRole("button", { name: "never fired" }));
    expect(within(browser).queryByText("wj*propose*fill")).toBeNull();
    fireEvent.click(within(browser).getByText("wj*detect*goal"));
    const view = screen.getByRole("region", { name: "Rule view" });
    await waitFor(() => expect(view.textContent).toContain("Does not match: condition 2 has no match"));
    expect(view.querySelector("tr.failing")?.textContent).toContain("(J2 ^contents 0)");
    expect(view.textContent).toContain("wj.soar : 12");

    // Why-not lists rules that could make the WME, with how far they match.
    fireEvent.change(within(browser).getByLabelText("Why-not pattern"), { target: { value: "(J2 ^contents 1)" } });
    fireEvent.submit(within(browser).getByLabelText("Why-not pattern"));
    await waitFor(() => expect(browser.textContent).toContain("1 of 3"));

    // Edit in place and save to the file.
    fireEvent.click(within(view).getByRole("button", { name: "Edit" }));
    const text = within(view).getByLabelText("Rule text") as HTMLTextAreaElement;
    expect(text.value).toContain("(halt)}");
    fireEvent.change(text, { target: { value: text.value.replace("(halt)", "(write done)") } });
    fireEvent.click(within(view).getByRole("button", { name: "Enter and save to file" }));
    await waitFor(() => expect(screen.getByRole("note").textContent).toContain("saved to /agents/wj.soar"));
    const edit = core.requests.find((r) => r.command === "soar/ruleEdit");
    expect(edit?.arguments).toMatchObject({ writeToFile: true, text: expect.stringContaining("(write done)") as unknown });
  });

  it("opens a rule from the preferences with its bindings and history", async () => {
    await attached();
    fireEvent.click(screen.getByRole("button", { name: "Step decision" }));
    const stack = await screen.findByRole("region", { name: "Goal stack" });
    await waitFor(() => expect(stack.textContent).toContain("O1"));
    fireEvent.click(within(stack).getByText("O1"));
    const inspector = screen.getByRole("region", { name: "Inspector" });
    await waitFor(() => expect(inspector.textContent).toContain("fake*propose*wait"));
    fireEvent.click(within(inspector).getByText("fake*propose*wait"));
    const view = await screen.findByRole("region", { name: "Rule view" });
    await waitFor(() => expect(view.textContent).toContain("Matches now: 1 instantiation."));
    const bindings = screen.getByRole("region", { name: "Instantiations" });
    expect(bindings.textContent).toContain("<j>");
    expect(bindings.textContent).not.toContain("<e*1>");
    const history = screen.getByRole("region", { name: "Firing history" });
    expect(history.querySelectorAll("rect.bar")).toHaveLength(2);
    // A bar goes back to the trace at that firing.
    fireEvent.click(history.querySelector("rect.bar")!);
    await waitFor(() => expect(screen.queryByRole("region", { name: "Rule view" })).toBeNull());
    expect(screen.getByRole("tab", { name: "Run" }).getAttribute("aria-selected")).toBe("true");
  });
});
