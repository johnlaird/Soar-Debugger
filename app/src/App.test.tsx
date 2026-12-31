import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The system file dialog: picks a file with a space in a Windows path.
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: () => Promise.resolve("C:\\My Agents\\count.soar"),
  save: () => Promise.resolve("C:\\Checkpoints\\soar1.json"),
}));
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
  let breakpoints: Record<string, unknown>[] = [];
  let listener: ((e: DapEvent) => void) | undefined;
  const records: TraceRow[] = [];
  // Watch level 1, Soar's default; `watch N` and `trace -p [remove]` change it.
  const watch = {
    decisions: true,
    phases: false,
    defaultRules: false,
    userRules: false,
    chunks: false,
    justifications: false,
    templates: false,
    wmes: false,
    preferences: false,
  };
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
        case "launch":
          // Embedded Soar-Rust announces stepping back before it answers.
          core.emit("capabilities", { capabilities: { supportsStepBack: true } });
          if (args.checkpoint) {
            decisions = 12;
            setTimeout(() => core.emit("stopped", { reason: "entry", soar: { decisions: { "1": 12 } } }), 0);
          }
          return [
            ok({
              soar: {
                kernel: "Soar-Rust 0.0.3 (embedded)",
                threads: [{ id: 1, name: "soar1" }],
                checkpoints: true,
                ...(args.checkpoint ? { checkpoint: { threadId: 1, decision: 12, warnings: [] } } : {}),
              },
            }),
          ];
        case "soar/saveCheckpoint":
          return [ok({ path: args.path, decision: decisions, steps: 1, warnings: [] })];
        case "stepBack":
        case "soar/restoreTo": {
          decisions = req.command === "stepBack" ? decisions - 1 : (args.decision as number);
          push("message", `--- Stepped back to decision ${decisions} ---`);
          setTimeout(() => core.emit("stopped", { reason: "step", soar: { decisions: { "1": decisions } } }), 0);
          return [ok({ decision: decisions })];
        }
        case "threads":
          return [ok({ threads: [{ id: 1, name: "soar1" }] })];
        case "evaluate": {
          const expression = args.expression as string;
          if (args.context === "repl") {
            const c = push("command", expression);
            push("output", `fake: ${expression}`, c);
            const level = /^watch (\d)$/.exec(expression);
            if (level) {
              const n = Number(level[1]);
              const firings = n >= 3;
              Object.assign(watch, {
                decisions: n >= 1,
                phases: n >= 2,
                defaultRules: firings,
                userRules: firings,
                chunks: firings,
                justifications: firings,
                templates: firings,
                wmes: n >= 4,
                preferences: n >= 5,
              });
            }
            const phases = /^trace -p( remove)?$/.exec(expression);
            if (phases) watch.phases = !phases[1];
          }
          return [ok({ result: `fake: ${expression}`, soar: { isError: false } })];
        }
        case "next": {
          decisions += 1;
          push("decision", `O: O${decisions} (wait)`);
          setTimeout(() => {
            core.emit("continued", { threadId: 1 });
            core.emit("soar/traceChanged", { threadId: 1, length: records.length });
            core.emit("stopped", { reason: "step", soar: { decisions: { "1": decisions }, phases: { "1": "apply" } } });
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
              userTrace: { ...watch },
            }),
          ];
        }
        case "soar/traceExport":
          return [ok({ text: records.map((r) => `${r.text}\n`).join(""), lines: records.length })];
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
        case "soar/history": {
          const records = Array.from({ length: decisions }, (_, i) => ({
            decision: i + 1,
            traceIndex: i,
            lines: [{ depth: 1, kind: "operator", id: `O${i + 1}`, name: "wait" }],
            firings: 2,
            changes: 6,
            outputs: i === 1 ? ["move"] : undefined,
            hits: i === 1 ? [1] : undefined,
            memory: i === 0 ? ["smem query"] : undefined,
            wmSize: 10 + i,
          }));
          return [
            ok({
              recording: true,
              path: "/tmp/x.events",
              size: 100,
              current: decisions,
              first: decisions ? 1 : 0,
              last: decisions,
              from: decisions ? 1 : 0,
              to: decisions,
              gaps: [],
              stackAtStart: [{ id: "S1", depth: 1 }],
              records,
            }),
          ];
        }
        case "soar/setBreakpoints": {
          const list = (args.breakpoints as Record<string, unknown>[]).map((b, i) => ({ ...b, id: i + 1, hits: 0 }));
          breakpoints = list;
          return [ok({ breakpoints: list })];
        }
        case "soar/breakpoints":
          return [ok({ breakpoints })];
        case "soar/modules":
          return [
            ok({
              smem: { available: true, enabled: true },
              epmem: { available: false },
              rl: { available: true, enabled: true },
              chunking: { available: true, enabled: false, mode: "never" },
            }),
          ];
        case "soar/smem":
          return [
            ok({
              command: "print @",
              nodes: [
                { id: "@2", wmes: [["name", "alpha"], ["next", "@1"]], activation: 1 },
                { id: "@1", wmes: [["name", "beta"]] },
              ],
              total: 2,
              messages: [],
              links: [],
            }),
          ];
        case "soar/rl":
          return [
            ok({
              values: [{ rule: "rl*right", value: 0.5, updates: 3 }],
              series: [
                { decision: 1, values: [["rl*right", 0]] },
                { decision: 3, values: [["rl*right", 0.5]] },
              ],
            }),
          ];
        case "soar/stats":
          return [
            ok({
              agent: "soar1",
              savedAt: 0,
              label: "",
              sources: [],
              stats: { decisions, firings: 2 * decisions, elaborations: 0, wmeChanges: 0, wmCurrent: 7, wmMean: 7, wmMax: 7, kernelTime: 0.01, totalTime: 0.01, phases: { input: 0, propose: 0.001, decide: 0, apply: 0.002, output: 0 } },
              outcome: "stopped",
              reason: "",
              topRules: [["fake*propose*wait", decisions]],
              chunksLearned: 0,
              series: [
                { decision: 0, kernelTime: 0, firings: 0, tokenBytes: 32704 },
                { decision: decisions, kernelTime: 0.01, firings: 2 * decisions, tokenBytes: 65408 },
              ],
            }),
          ];
        case "soar/runSummaries":
          return [ok({ directory: "/home/u/.soar-debugger/runs", summaries: [] })];
        case "soar/saveRunSummary":
          return [ok({ path: "/home/u/.soar-debugger/runs/soar1-1.json" })];
        case "soar/setFast":
          return [ok({ fast: args.fast as boolean })];
        case "soar/datamap":
          return [
            ok({
              loaded: true,
              project: "/agents/counter.vsa.json",
              rules: 5,
              files: 1,
              missingFiles: 0,
              fast: false,
              checked: 40,
              unmapped: [],
              issues: [
                {
                  kind: "value",
                  path: "top state",
                  attr: "count",
                  values: ["4", "5"],
                  expected: "an integer from 0 to 3",
                  rules: ["count*up"],
                  environment: false,
                  count: 2,
                  firstDecision: 4,
                  lastDecision: 5,
                  example: { timetag: 30, id: "S1", attr: "count", value: "5" },
                },
              ],
              ...(args.coverage
                ? {
                    coverage: {
                      attributes: 4,
                      created: 3,
                      tested: 3,
                      neverCreated: [{ path: "top state ^unused", created: false, tested: false }],
                      createdNotTested: [],
                      testedNotCreated: [],
                      unseenValues: [
                        { path: "top state ^mode", created: true, tested: true, unseenValues: ["wait"], testedUnseen: ["wait"] },
                      ],
                      rules: 5,
                      files: 1,
                      missingFiles: 0,
                    },
                  }
                : {}),
            }),
          ];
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
  fireEvent.click(await screen.findByRole("button", { name: "Attach" }));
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
    fireEvent.click(screen.getByRole("button", { name: "Decision" }));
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
    // The counter then follows the agent's own count, read with its state.
    expect(document.querySelector(".decision")?.textContent).toMatch(/^Decision \d/);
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

  it("copies the visible trace to the clipboard", async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal("navigator", Object.assign(Object.create(navigator) as Navigator, { clipboard: { writeText } }));
    try {
      const core = await attached();
      const copy = screen.getByRole("button", { name: "Copy" });
      fireEvent.click(copy);
      expect(await screen.findByText("The trace shows no lines to copy.")).toBeTruthy();
      expect(writeText).not.toHaveBeenCalled();
      type("print s1");
      fireEvent.keyDown(prompt(), { key: "Enter" });
      await screen.findByText("fake: print s1");
      fireEvent.click(screen.getByLabelText("Fold line"));
      await waitFor(() => expect(screen.queryByText("fake: print s1")).toBeNull());
      fireEvent.click(copy);
      expect(await screen.findByText("Copied 2 lines of the trace")).toBeTruthy();
      expect(writeText).toHaveBeenCalledWith("print s1\nfake: print s1\n");
      const sent = core.requests.filter((r) => r.command === "soar/traceExport").at(-1)?.arguments;
      // The view on screen, folds included, and no file written.
      expect(sent).toMatchObject({ returnText: true, view: { fold: { toggled: [0] } } });
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("sets what the trace shows in the Settings layout, through the watch command", async () => {
    const core = await attached();
    fireEvent.click(screen.getByRole("tab", { name: "Settings" }));
    const box = (section: string, name: string) =>
      within(screen.getByRole("region", { name: section })).getByLabelText(name) as HTMLInputElement;
    // Soar's default, watch 1: decisions, plus the commands typed.
    await waitFor(() => expect(box("Watch", "Decisions").checked).toBe(true));
    expect(box("Watch", "Phases").checked).toBe(false);
    expect(box("Watch", "Firings").checked).toBe(false);
    expect(box("Also show", "Commands").checked).toBe(true);
    fireEvent.click(box("Watch", "Phases"));
    await waitFor(() => expect(evaluated(core)).toEqual(["trace -p"]));
    await waitFor(() => expect(box("Watch", "Phases").checked).toBe(true));
    expect((within(screen.getByRole("region", { name: "Watch" })).getByLabelText("Watch level") as HTMLSelectElement).value).toBe("2");
    fireEvent.change(within(screen.getByRole("region", { name: "Watch" })).getByLabelText("Watch level"), { target: { value: "3" } });
    await waitFor(() => expect(box("Watch", "Firings").checked).toBe(true));
    fireEvent.click(box("Fold", "Substates"));
    // The trace follows: firings shown, WM changes not, substates folded.
    fireEvent.click(screen.getByRole("tab", { name: "Run" }));
    await waitFor(() => {
      const last = core.requests.filter((r) => r.command === "soar/trace" && (r.arguments as { view?: ViewSpec } | undefined)?.view).at(-1);
      const view = (last?.arguments as { view: ViewSpec }).view;
      expect(view.kinds).toContain("firing");
      expect(view.kinds).not.toContain("wmeAdd");
      expect(view.fold.substates).toBe(true);
    });
    // The Run layout has no watch switches of its own.
    expect(screen.queryByRole("region", { name: "Watch" })).toBeNull();
  });

  it("saves the Settings choices and uses them in the next session", async () => {
    const core = await attached();
    // Nothing is sent to an agent when new agents start at Soar's own level.
    expect(evaluated(core)).toEqual([]);
    fireEvent.click(screen.getByRole("tab", { name: "Settings" }));
    fireEvent.click(within(screen.getByRole("region", { name: "Also show" })).getByLabelText("Print"));
    fireEvent.click(within(screen.getByRole("region", { name: "Fold" })).getByLabelText("Substates"));
    const depth = screen.getByLabelText(/Print depth/) as HTMLSelectElement;
    expect(depth.value).toBe("2");
    fireEvent.change(depth, { target: { value: "3" } });
    fireEvent.change(screen.getByLabelText(/New agents start at/), { target: { value: "3" } });
    await waitFor(() =>
      expect(JSON.parse(localStorage.getItem("soar-debugger.settings")!)).toEqual({
        alsoShow: ["messages", "commands"],
        fold: { substates: true, decisions: false, phases: false, firings: false },
        printDepth: 3,
        startupWatch: 3,
      }),
    );
    // The agent already there keeps its level.
    expect(evaluated(core)).toEqual([]);

    cleanup();
    const next = await attached();
    await waitFor(() => expect(evaluated(next)).toEqual(["watch 3"]));
    fireEvent.click(screen.getByRole("tab", { name: "Settings" }));
    expect((screen.getByLabelText(/Print depth/) as HTMLSelectElement).value).toBe("3");
    expect(
      (within(screen.getByRole("region", { name: "Fold" })).getByLabelText("Substates") as HTMLInputElement).checked,
    ).toBe(true);
    expect(
      (within(screen.getByRole("region", { name: "Also show" })).getByLabelText("Print") as HTMLInputElement).checked,
    ).toBe(false);
  });

  it("resizes the Run layout's panes with the bars between them", async () => {
    await attached();
    const left = screen.getByRole("separator", { name: "Resize the left pane" });
    fireEvent.keyDown(left, { key: "ArrowRight" });
    fireEvent.keyDown(screen.getByRole("separator", { name: "Resize the timeline pane" }), { key: "ArrowUp", shiftKey: true });
    expect(JSON.parse(localStorage.getItem("soar-debugger.paneSizes")!)).toEqual({ left: 250, right: 380, bottom: 300 });
    const window = document.querySelector(".window") as HTMLElement;
    expect(window.style.getPropertyValue("--left-w")).toBe("250px");
    fireEvent.doubleClick(left);
    expect(window.style.getPropertyValue("--left-w")).toBe("240px");
    expect(localStorage.getItem("soar-debugger.paneSizes")).toBeNull();
  });

  it("puts the run commands in a bar above the timeline, in every layout", async () => {
    await attached();
    const bar = screen.getByRole("toolbar", { name: "Commands" });
    for (const name of ["init-soar", "Phase", "Decision", "Run", "Stop", "Fast Execution", "Source…", "Edit buttons"])
      expect(within(bar).getByRole("button", { name })).toBeTruthy();
    expect(within(bar).getByRole("combobox", { name: "Watch level" })).toBeTruthy();
    const top = document.querySelector("header.toolbar") as HTMLElement;
    expect(within(top).queryByRole("button", { name: "Phase" })).toBeNull();
    expect(within(top).getByText(/Decision/)).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "Rules" }));
    expect(screen.getByRole("toolbar", { name: "Commands" })).toBe(bar);
  });

  it("shows a rule that Visual Soar asks about", async () => {
    const core = await attached();
    const send = (action: string, message: string) =>
      act(() => core.emit("soar/ruleFromEditor", { threadId: 1, name: "wait*apply", action, message }));
    // Loading leaves the layout alone.
    send("loaded", "Loaded wait*apply in soar1.");
    expect(await screen.findByText("Loaded wait*apply in soar1.")).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Rules" }).getAttribute("aria-selected")).toBe("false");
    send("matches", "Showing the matches of wait*apply in soar1.");
    await waitFor(() =>
      expect(screen.getByRole("tab", { name: "Rules" }).getAttribute("aria-selected")).toBe("true"),
    );
    await waitFor(() =>
      expect(core.requests.some((r) => r.command === "soar/rule" && JSON.stringify(r.arguments).includes("wait*apply"))).toBe(true),
    );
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

  it("shows the goal stack and working memory with change marks, and no task panel", async () => {
    const core = await attached();
    const stack = await screen.findByRole("region", { name: "State stack" });
    await waitFor(() => expect(stack.textContent).toContain("S1"));
    expect(screen.queryByRole("region", { name: "Task panel" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Decision" }));
    await waitFor(() => expect(stack.textContent).toContain("O1 (wait)"));
    const inspector = screen.getByRole("region", { name: "Inspector" });
    await waitFor(() => expect(inspector.querySelector(".wme.added")?.textContent).toContain("^operator"));
    // Support of the root's WMEs, from soar/wmeSupport.
    await waitFor(() => expect(inspector.querySelector(".support-o")).not.toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Decision" }));
    await waitFor(() => expect(inspector.querySelector(".wme.removed")?.textContent).toContain("O1"));
    expect(core.requests.some((r) => r.command === "soar/state")).toBe(true);
  });

  it("links the selection: an operator opens its preferences; a pattern finds WMEs", async () => {
    await attached();
    fireEvent.click(screen.getByRole("button", { name: "Decision" }));
    const stack = await screen.findByRole("region", { name: "State stack" });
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

  it("goes back up the working-memory graph, by a parent or with Back", async () => {
    await attached();
    const inspector = screen.getByRole("region", { name: "Inspector" });
    fireEvent.click(await within(inspector).findByRole("button", { name: "Graph" }));
    const back = within(inspector).getByRole("button", { name: "‹ Back" }) as HTMLButtonElement;
    const root = () => inspector.querySelector(".wm-tools .id")?.textContent;
    const node = (id: string, cls: string) =>
      [...inspector.querySelectorAll(`.wm-graph .node.${cls}`)].find((n) => n.querySelector("text")?.textContent === id)!;
    expect(root()).toBe("S1");
    expect(back.disabled).toBe(true);
    // The pane was scrolled to reach the node; it returns to show the new root.
    const pane = inspector.closest(".right")!;
    pane.scrollTop = pane.scrollLeft = 200;
    fireEvent.click(node("I1", "ident"));
    expect(root()).toBe("I1");
    expect([pane.scrollTop, pane.scrollLeft]).toEqual([0, 0]);
    // S1 points to I1, so it stands to its left.
    fireEvent.click(node("S1", "parent"));
    expect(root()).toBe("S1");
    fireEvent.click(node("D1", "ident"));
    expect(root()).toBe("D1");
    fireEvent.click(back);
    expect(root()).toBe("S1");
    fireEvent.click(back);
    expect(root()).toBe("I1");
    // An identifier with no WMEs of its own can be the root too.
    fireEvent.click(node("I3", "ident"));
    expect(root()).toBe("I3");
    expect(inspector.textContent).toContain("I3 has no WMEs of its own.");
    fireEvent.click(node("I1", "parent"));
    expect(root()).toBe("I1");
    fireEvent.click(back);
    expect(root()).toBe("I3");
    fireEvent.click(back);
    expect(root()).toBe("I1");
    fireEvent.click(back);
    expect(root()).toBe("S1");
    expect(back.disabled).toBe(true);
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
    fireEvent.click(within(browser).getByTitle("wj*detect*goal"));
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
    // The changed lines are shown before the file is written.
    fireEvent.click(within(view).getByRole("button", { name: "Enter and save to file…" }));
    const changes = within(view).getByRole("region", { name: "Changes to the file" });
    expect(changes.textContent).toContain("− ");
    expect(changes.textContent).toContain("(write done)");
    expect(core.requests.some((r) => r.command === "soar/ruleEdit")).toBe(false);
    fireEvent.click(within(changes).getByRole("button", { name: "Save to wj.soar" }));
    await waitFor(() => expect(screen.getByRole("note").textContent).toContain("saved to /agents/wj.soar"));
    const edit = core.requests.find((r) => r.command === "soar/ruleEdit");
    expect(edit?.arguments).toMatchObject({ writeToFile: true, text: expect.stringContaining("(write done)") as unknown });
  });

  it("opens a rule from the preferences with its bindings and history", async () => {
    await attached();
    fireEvent.click(screen.getByRole("button", { name: "Decision" }));
    const stack = await screen.findByRole("region", { name: "State stack" });
    await waitFor(() => expect(stack.textContent).toContain("O1"));
    fireEvent.click(within(stack).getByText("O1"));
    const inspector = screen.getByRole("region", { name: "Inspector" });
    await waitFor(() => expect(inspector.textContent).toContain("fake*propose*wait"));
    fireEvent.click(within(inspector).getByRole("link", { name: "fake*propose*wait" }));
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
    // The Run layout's Rule matches tab shows the rule last opened, one match whole.
    const inspector2 = screen.getByRole("region", { name: "Inspector" });
    fireEvent.click(within(inspector2).getByRole("tab", { name: "Rule matches" }));
    await waitFor(() => expect(inspector2.textContent).toContain("Matches now: 1 instantiation."));
    expect(inspector2.textContent).toContain("Instantiation 1 of 1");
    expect(inspector2.querySelector(".match-rows")!.textContent).toContain("^jug J1");
  });

  it("shows the timeline, looks back at an earlier decision and adds a breakpoint", async () => {
    const core = await attached();
    fireEvent.click(screen.getByRole("button", { name: "Decision" }));
    await screen.findByText("Decision 1");
    fireEvent.click(screen.getByRole("button", { name: "Decision" }));
    await screen.findByText("Decision 2");
    fireEvent.click(screen.getByRole("button", { name: "Decision" }));
    await screen.findByText("Decision 3");
    const timeline = screen.getByRole("region", { name: "Decision timeline" });
    await waitFor(() => expect(timeline.querySelectorAll(".bar-op").length).toBe(3));
    // Where the agent is in its decision cycle.
    expect(within(timeline).getByRole("list", { name: "Stopped before the apply phase" })).not.toBeNull();
    expect(timeline.querySelector(".output-mark")).not.toBeNull();
    expect(timeline.querySelector(".hit-mark")).not.toBeNull();

    // Click the first column: look back at decision 1.
    const svg = timeline.querySelector("svg")!;
    svg.getBoundingClientRect = () => ({ left: 0, top: 0, right: 800, bottom: 100, width: 800, height: 100, x: 0, y: 0, toJSON: () => ({}) });
    fireEvent.click(svg, { clientX: 70 });
    await screen.findByText(/Looking back at decision 1\./);
    await waitFor(() =>
      expect(core.requests.some((r) => r.command === "soar/state" && (r.arguments as { decision?: number }).decision === 1)).toBe(true),
    );
    fireEvent.click(screen.getByRole("button", { name: "1 ▶" }));
    await screen.findByText(/Looking back at decision 2\./);
    fireEvent.click(screen.getByRole("button", { name: "Return to now" }));
    await waitFor(() => expect(screen.queryByText(/Looking back/)).toBeNull());

    // Add an operator breakpoint; it is sent to the core and saved.
    const panel = screen.getByRole("region", { name: "Breakpoints" });
    fireEvent.click(within(panel).getByRole("button", { name: "+ Add" }));
    fireEvent.change(within(panel).getByLabelText(/operator name/), { target: { value: "go-to" } });
    fireEvent.click(within(panel).getByRole("button", { name: "Add" }));
    await within(panel).findByText("go-to");
    const sent = core.requests.filter((r) => r.command === "soar/setBreakpoints").pop()!;
    expect((sent.arguments as { breakpoints: { name: string }[] }).breakpoints[0]?.name).toBe("go-to");
    expect(localStorage.getItem("soar-debugger.breakpoints")).toContain("go-to");
  });

  it("scrolls a run longer than the timeline instead of squeezing it", async () => {
    await attached();
    const timeline = screen.getByRole("region", { name: "Decision timeline" });
    fireEvent.change(within(timeline).getByLabelText("Decisions shown"), { target: { value: "20" } });
    for (let d = 1; d <= 30; d++) {
      fireEvent.click(screen.getByRole("button", { name: "Decision" }));
      await screen.findByText(`Decision ${d}`);
    }
    const bars = () => [...timeline.querySelectorAll(".bar-op title")].map((t) => t.textContent);
    // The latest 20 (and the one at the edge), with room to scroll to the others.
    await waitFor(() => expect(bars().at(-1)).toContain("O30"));
    expect(bars().length).toBeLessThanOrEqual(21);
    expect(within(timeline).queryByRole("button", { name: "Latest" })).toBeNull();
    const plot = timeline.querySelector(".timeline-plot") as HTMLElement;
    const track = timeline.querySelector(".timeline-track") as HTMLElement;
    expect(parseFloat(track.style.width)).toBeGreaterThan(200);
    // jsdom has no layout; 200 is the timeline's least width.
    Object.defineProperty(plot, "clientWidth", { value: 200 });
    plot.scrollLeft = 0;
    fireEvent.scroll(plot);
    await waitFor(() => expect(bars()[0]).toContain("O1)"));
    fireEvent.click(within(timeline).getByRole("button", { name: "Latest" }));
    await waitFor(() => expect(bars().at(-1)).toContain("O30"));
  });

  it("turns Fast Execution on and off from the run controls", async () => {
    const core = await attached();
    const fast = screen.getByRole("button", { name: "Fast Execution" });
    expect(fast.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(fast);
    await waitFor(() => expect(fast.getAttribute("aria-pressed")).toBe("true"));
    expect(core.requests.filter((r) => r.command === "soar/setFast").pop()?.arguments).toEqual({ fast: true });
    // Nothing is recorded meanwhile, so the record switch is off limits.
    const record = screen.getByRole("checkbox", { name: /record/ }) as HTMLInputElement;
    expect(record.disabled).toBe(true);
    fireEvent.click(fast);
    await waitFor(() => expect(fast.getAttribute("aria-pressed")).toBe("false"));
    expect(record.disabled).toBe(false);
  });

  it("orders the start page: the agent to load, then kernels, then attach", async () => {
    render(<App transport={fakeCore()} />);
    const buttons = (await screen.findAllByRole("button"))
      .map((b) => b.textContent)
      .filter((t) => t?.startsWith("Start") || t === "Attach" || t === "Browse…");
    expect(buttons).toEqual(["Browse…", "Start CSoar", "Start Soar-Rust", "Browse…", "Attach"]);
    expect(screen.queryByText(/demo kernel/)).toBeNull();
  });

  it("saves a checkpoint, and resumes from one on the start page", async () => {
    const core = fakeCore();
    render(<App transport={core} />);
    fireEvent.click(await screen.findByRole("button", { name: "Start Soar-Rust" }));
    await screen.findByText(/embedded/);
    fireEvent.click(screen.getByRole("button", { name: "Decision" }));
    await screen.findByText("Decision 1");
    fireEvent.click(screen.getByRole("button", { name: "Checkpoint…" }));
    await screen.findByText(/Saved a checkpoint at decision 1/);
    expect(core.requests.find((r) => r.command === "soar/saveCheckpoint")!.arguments).toEqual({
      threadId: 1,
      path: "C:\\Checkpoints\\soar1.json",
    });

    cleanup();
    const next = fakeCore();
    render(<App transport={next} />);
    const resume = await screen.findByRole("button", { name: "Resume" });
    expect(resume).toHaveProperty("disabled", true);
    fireEvent.change(screen.getByLabelText("Checkpoint file"), { target: { value: "/cps/soar1.json" } });
    fireEvent.click(resume);
    await screen.findByText(/Restored the checkpoint at decision 12/);
    await screen.findByText("Decision 12");
    expect(next.requests.find((r) => r.command === "launch")!.arguments).toEqual({
      checkpoint: "/cps/soar1.json",
      soarPath: "soar",
    });
  });

  it("starts an installed Soar-Rust, or the built-in copy when asked", async () => {
    const core = fakeCore();
    render(<App transport={core} />);
    fireEvent.change(await screen.findByLabelText("Soar-Rust program or folder"), {
      target: { value: "C:\\SoarRust" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Start Soar-Rust" }));
    await screen.findByText(/embedded/);
    expect(core.requests.find((r) => r.command === "launch")!.arguments).toEqual({
      kernel: "soar-rust",
      soarRustPath: "C:\\SoarRust",
    });

    cleanup();
    const next = fakeCore();
    render(<App transport={next} />);
    expect((await screen.findByLabelText("Soar-Rust program or folder")) as HTMLInputElement).toHaveProperty(
      "value",
      "C:\\SoarRust",
    );
    fireEvent.click(screen.getByRole("checkbox", { name: /built into the debugger/ }));
    expect(screen.getByLabelText("Soar-Rust program or folder")).toHaveProperty("disabled", true);
    fireEvent.click(screen.getByRole("button", { name: "Start Soar-Rust" }));
    await screen.findByText(/embedded/);
    expect(next.requests.find((r) => r.command === "launch")!.arguments).toEqual({
      kernel: "soar-rust",
      builtIn: true,
    });
    localStorage.clear();
  });

  it("steps back with embedded Soar-Rust, and goes back to a decision from the timeline", async () => {
    const core = fakeCore();
    render(<App transport={core} />);
    fireEvent.change(await screen.findByLabelText("Source file"), { target: { value: "/agents/count.soar" } });
    fireEvent.click(screen.getByRole("button", { name: "Start Soar-Rust" }));
    await screen.findByText(/Soar-Rust 0.0.3 \(embedded\)/);
    const launch = core.requests.find((r) => r.command === "launch")!;
    expect(launch.arguments).toEqual({ kernel: "soar-rust", source: "/agents/count.soar" });
    expect(screen.queryByRole("button", { name: "Re-run to here (init-soar)" })).toBeNull();

    for (const d of [1, 2, 3]) {
      fireEvent.click(screen.getByRole("button", { name: "Decision" }));
      await screen.findByText(`Decision ${d}`);
    }
    fireEvent.click(screen.getByRole("button", { name: "◀ Step back" }));
    await screen.findByText("Decision 2");

    const timeline = screen.getByRole("region", { name: "Decision timeline" });
    await waitFor(() => expect(timeline.querySelectorAll(".bar-op").length).toBe(2));
    const svg = timeline.querySelector("svg")!;
    svg.getBoundingClientRect = () => ({ left: 0, top: 0, right: 800, bottom: 100, width: 800, height: 100, x: 0, y: 0, toJSON: () => ({}) });
    fireEvent.click(svg, { clientX: 70 });
    await screen.findByText(/Looking back at decision 1\./);
    fireEvent.click(screen.getByRole("button", { name: "Go back to here" }));
    await screen.findByText("Decision 1");
    const restore = core.requests.find((r) => r.command === "soar/restoreTo")!;
    expect((restore.arguments as { decision: number }).decision).toBe(1);
    await waitFor(() => expect(screen.queryByText(/Looking back/)).toBeNull());
  });

  it("shows memories, RL values and statistics, and saves a run summary", async () => {
    const core = await attached();
    fireEvent.click(screen.getByRole("button", { name: "Decision" }));
    await screen.findByText("Decision 1");
    const timeline = screen.getByRole("region", { name: "Decision timeline" });
    await waitFor(() => expect(timeline.querySelector(".memory-mark")).not.toBeNull());

    fireEvent.click(screen.getByRole("tab", { name: "Memories & statistics" }));
    const tabs = screen.getByRole("tablist", { name: "Memories" });
    await within(tabs).findByRole("tab", { name: "Semantic memory" });
    // No episodic memory in this kernel; chunking is there but off.
    expect(within(tabs).queryByRole("tab", { name: /Episodic/ })).toBeNull();
    expect(within(tabs).getByRole("tab", { name: /Chunking/ }).textContent).toContain("(off)");

    // Statistics first: cards, firings per rule, and saving a summary.
    await screen.findByText("Rule firings");
    expect(screen.getAllByTitle("fake*propose*wait").length).toBeGreaterThan(0);
    fireEvent.change(screen.getByLabelText("Run label"), { target: { value: "v1" } });
    fireEvent.click(screen.getByRole("button", { name: "Save run summary" }));
    await screen.findByText(/Run summary saved to/);
    expect(core.requests.find((r) => r.command === "soar/saveRunSummary")?.arguments).toMatchObject({ label: "v1" });
    // Msec per decision and firings against token memory; no WM-size graph.
    expect(screen.getByRole("img", { name: "Msec per decision" }).querySelector("polyline")).not.toBeNull();
    expect(screen.getByRole("img", { name: "Rule firings per decision and tokens" })).toBeTruthy();
    // This kernel (like CSoar) has no token counts: its token memory is shown.
    expect(screen.getByText("Token memory (KB)")).toBeTruthy();
    expect(screen.queryByText(/Working-memory size/)).toBeNull();

    fireEvent.click(within(tabs).getByRole("tab", { name: "Semantic memory" }));
    const tree = await screen.findByRole("tree", { name: "Long-term identifiers" });
    // @1 is reached from @2, so only @2 is a root; unfold it.
    expect(within(tree).getAllByRole("treeitem")).toHaveLength(1);
    fireEvent.click(within(tree).getByRole("button", { name: "Unfold" }));
    expect(within(tree).getByText("beta")).toBeTruthy();

    fireEvent.click(within(tabs).getByRole("tab", { name: "Reinforcement learning" }));
    await screen.findByRole("cell", { name: "rl*right" });
    expect(screen.getByRole("img", { name: "RL values over decisions" }).querySelector("polyline")).not.toBeNull();

    // A rule's name anywhere opens it in the Rules layout.
    fireEvent.click(screen.getByRole("link", { name: "rl*right" }));
    expect(screen.getByRole("tab", { name: "Rules" }).getAttribute("aria-selected")).toBe("true");
    const view = await screen.findByRole("region", { name: "Rule view" });
    await waitFor(() => expect(view.textContent).toContain("rl*right"));
  });

  it("lists datamap issues with their rules, and coverage", async () => {
    await attached();
    fireEvent.click(screen.getByRole("tab", { name: /^Datamap/ }));
    const issues = await screen.findByRole("region", { name: "Datamap issues" });
    await within(issues).findByText("top state ^count");
    expect(within(issues).getByText("wrong value")).toBeTruthy();
    expect(within(issues).getByText("expected an integer from 0 to 3")).toBeTruthy();
    expect(screen.getByText("counter.vsa.json")).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: "Coverage" }));
    const coverage = await screen.findByRole("region", { name: "Datamap coverage" });
    await within(coverage).findByText(/3 of 4 datamap attributes created/);
    expect(within(coverage).getByText("top state ^unused")).toBeTruthy();

    // The rule that made the WME opens in the Rules layout.
    fireEvent.click(screen.getByRole("tab", { name: "Issues (1)" }));
    fireEvent.click(await screen.findByRole("link", { name: "count*up" }));
    expect(screen.getByRole("tab", { name: "Rules" }).getAttribute("aria-selected")).toBe("true");
  });

  it("sources a file picked with the dialog", async () => {
    const core = await attached();
    fireEvent.click(screen.getByRole("button", { name: "Source…" }));
    await waitFor(() =>
      expect(core.requests.some((r) => (r.arguments as { expression?: string }).expression === "source {C:/My Agents/count.soar}")).toBe(true),
    );
  });

  it("runs, adds and keeps command buttons", async () => {
    const core = await attached();
    const bar = screen.getByRole("toolbar", { name: "Command buttons" });
    fireEvent.click(within(bar).getByRole("button", { name: "Edit buttons" }));
    fireEvent.click(within(bar).getByRole("button", { name: "+ Add button" }));
    const labels = within(bar).getAllByLabelText("Button label");
    const commands = within(bar).getAllByLabelText("Button command");
    fireEvent.change(labels[labels.length - 1]!, { target: { value: "Ops" } });
    fireEvent.change(commands[commands.length - 1]!, { target: { value: "print <o>\nprint <s>" } });
    fireEvent.click(within(bar).getByRole("button", { name: "Done" }));
    expect(localStorage.getItem("soar-debugger.commandButtons")).toContain("Ops");
    fireEvent.click(within(bar).getByRole("button", { name: "Ops" }));
    await waitFor(() => {
      const sent = core.requests.map((r) => (r.arguments as { expression?: string }).expression);
      expect(sent).toContain("print <o>");
      expect(sent).toContain("print <s>");
    });
  });

  it("changes and saves the background, fonts and font size", async () => {
    await attached();
    // Appearance is in the Settings layout, not the toolbar.
    expect(screen.queryByRole("button", { name: "Appearance" })).toBeNull();
    fireEvent.click(screen.getByRole("tab", { name: "Settings" }));
    const menu = screen.getByRole("region", { name: "Appearance" });
    fireEvent.click(within(menu).getByRole("button", { name: "Light rust" }));
    fireEvent.change(within(menu).getByLabelText("Font size"), { target: { value: "16" } });
    const root = document.documentElement.style;
    expect(root.getPropertyValue("--canvas")).toBe("#ebcdb9");
    expect(root.fontSize).toBe("16px");
    expect(JSON.parse(localStorage.getItem("soar-debugger.appearance")!)).toMatchObject({
      background: "Light rust",
      fontSize: 16,
    });
    fireEvent.click(within(menu).getByRole("button", { name: "Reset to defaults" }));
    expect(root.fontSize).toBe("13px");
  });
});
