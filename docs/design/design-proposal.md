# A New Soar Debugger: Design Proposal

Dec 10, 2026 · Claude, supervised by John E. Laird

## Summary

The proposed debugger keeps the interaction window and trace at its center and adds linked views of working memory, the goal stack, rule matches and a decision timeline, so a developer can move from a trace line to the structures and rules behind it with one click. The recommended implementation is a Rust core with a TypeScript user interface, packaged with Tauri 2.

What the design adds over the current Java debugger:

- **A structured trace.** Every trace line is an object linked to its decision, operator, rule firing and working-memory changes; it can be folded, filtered and searched without re-running.
- **Linked selection.** Clicking an identifier, operator or rule name anywhere selects it in every view.
- **Change-aware working memory.** WMEs added or removed in the last decision are marked, and any identifier can be shown as a tree or a graph.
- **Explanations.** For each rule, which conditions match and which do not; for each operator, the preferences behind its selection or the impasse.
- **A decision timeline with history.** The debugger records each decision's changes, so a past decision's state can be inspected after the agent has moved on; conditional breakpoints stop on operators, WME patterns, impasses or rule firings.
- **Views for the library conventions.** A task panel shows desireds and their achievement, and failed or rejected operators. *Deferred (12 December 2026): the task panel and its conventions file were taken out of the debugger and moved to the to-do list, to come back once the Soar library's conventions file exists.*

The debugger connects to any kernel through SML, so it works with Soar 9.6 and with Soar-Rust once Soar-Rust speaks SML. Soar-Rust can also be linked in directly, which allows true stepping back.

## The current Java debugger

The Java debugger works well as a command console with a trace, and the new design keeps that. Its other views are text panes that re-run a print command after each run, which limits what they can show.

| Area | What works today | Limit |
| --- | --- | --- |
| Interaction and trace | Command line, watch levels, a foldable tree trace built from the XML trace | Search and filtering act on text; a line is not linked to the WMEs or firing behind it |
| Working-memory panes | `print` of a state or operator, refreshed after each run | Text only; no marking of what changed; deep structures need repeated `print --depth` |
| Rules | `matches`, `print` of a rule, `firing-counts` typed as commands | No side-by-side view of a rule and its partial matches; no link from a trace firing to the rule |
| Run control | Step, run 1 decision, run, stop; `interrupt` on rules | No breakpoints on operators, WME patterns or impasses; no way to look back at an earlier decision |
| Long-term memory, learning | Commands for smem, epmem, RL and `explain` | No browsers for them |
| Layout and platform | Configurable layouts, several agents, remote kernels | Java 8 and SWT; dated look; brittle layout files; poor with traces of millions of lines |

The design below keeps the first row and replaces the rest.

## Main window

The main window has five regions around the trace, and every region follows one shared selection: the current decision, plus any identifier, operator or rule the developer clicks.

- **Toolbar:** agent tabs, run controls (step phase, step decision, run N, run until breakpoint, stop), the decision counter and a kernel status light.
- **Left column:** the goal stack (states, impasses, selected operators) and the task panel (desireds, achieved marks, rejected or failed operators; deferred, see below).
- **Center:** the trace above the interaction window, as today.
- **Right column:** an inspector with tabs for working memory, the selected operator's preferences, and the selected rule with its matches.
- **Bottom strip:** the decision timeline, with breakpoints and impasses marked, and a slider to look back at any recorded decision.

Each region can be resized, hidden, or torn off into its own window; layouts are saved as named presets (for example "Trace only", "Rule debugging", "Thor run").

![Main window mockup](mockups/main.png)

*Figure 1. Main window, stopped at a breakpoint in a look-ahead substate of water-jug. The selected state S3 is shown in the goal stack, the trace and the inspector at once; the inspector marks the WMEs changed since decision 24.*

## Interaction window and trace

The interaction window and trace behave as they do now: commands typed at the prompt, output and trace in one scrolling pane, watch levels unchanged. The difference is that the debugger builds the trace from Soar's XML trace events, so each line is a record it can index, fold and link.

**Trace**

- Folds by decision, by substate and by phase; a substate's whole search folds to one line showing its result.
- Filters by kind (decisions, firings, WME changes, preferences, print output) without re-running; filters change the view, not the record.
- Searches by text, rule name, operator name or identifier, with next and previous hits.
- Colors the kinds: decisions, impasses, rule firings, WME additions and removals, warnings and errors.
- Links: an identifier opens it in the inspector; a rule name opens the rule; a decision number moves the timeline there.
- Holds millions of lines: the full trace is kept on disk by the core and the view loads only the visible part.
- Exports the visible, filtered trace as text.

**Interaction window**

- Command history across sessions, with search.
- Completion for commands, options, rule names and identifiers in working memory.
- Multi-line entry for `sp` with highlighting and bracket matching.
- Errors from `source` and `sp` link to the file and line.
- Commands can be typed while the agent runs; they are queued for the next stop.

![Trace and interaction mockup](mockups/trace.png)

*Figure 2. Trace and interaction window. Kind filters and a rule search (3 of 7 hits) work on the recorded trace; hovering an identifier shows its WMEs; the prompt completes rule names; an `sp` entered at the prompt can be written back to its file.*

## Working memory, goal stack and task panel

Working memory is shown as an expandable tree rooted at any identifier, with the last decision's changes marked, so the developer sees what an operator did without comparing two prints.

**Working-memory inspector**

- Tree view: expand identifiers in place; shared identifiers and cycles are shown once and then as links.
- Graph view: the same structure drawn as nodes and arrows, for a few levels around the selected identifier.
- Change marks: green for WMEs added in the selected decision, struck-through red for WMEs removed; a toggle shows changes since any earlier decision.
- Support: each WME shows whether it is o-supported or i-supported and which rule created it; acceptable preferences are shown separately from WMEs.
- Pins: any identifier can be pinned so it stays visible as the selection changes (for example `^io.input-link` or `^world`).
- Filters by attribute, and a WME-pattern search such as `(<s> ^desired.object <o>)`.

**Goal stack**

- One row per state, with its impasse type, the selected operator and its name, and the decision where the state started.
- Selecting a state roots the inspector there; selecting an operator opens its preferences.
- The preferences tab lists every candidate operator with its acceptable, best, better, indifferent, reject and numeric preferences, and the rules that made them, so a tie or conflict shows its cause.

**Task panel (library conventions)**
*Deferred (12 December 2026): the task panel and its conventions file were taken out of the debugger and moved to the to-do list, to come back once the Soar library's conventions file exists. The desireds came back on 22 December 2026 as a panel of their own below the goal stack, for one state at a time.*


- Desireds on the top state and in each substate, with achieved marks and standing desireds labelled.
- Rejected operators, output errors and stuck-wait counts from the agent-world rules.
- What it reads is set in a small configuration file, so other conventions can be shown without changing the debugger.

![Working memory and preferences mockup](mockups/wm.png)

*Figure 3. Graph view of S3 with additions since decision 24 in green and a WME-pattern search hit, beside the preferences tab explaining the operator tie in S1 and its look-ahead evaluations.*

## Rules, matches and why-not

The rule view answers the most common debugging question, "why didn't this rule fire?", by showing each condition of the rule with the number of partial matches that reach it and marking the first condition that fails.

- **Rule browser:** all rules, grouped by the file they were sourced from and filterable by name, type (propose, apply, elaborate, chunk, justification) and firing count. The debugger records the file and line of each rule as it sources files.
- **Rule view:** the rule's text, highlighted, beside its match counts per condition (from `matches`), with the failing condition marked and, for it, the WMEs that come closest to matching.
- **Instantiations:** for a rule that matches, each instantiation with its variable bindings; clicking a binding opens the identifier.
- **Firing history:** the decisions where the rule fired, linked to the trace and the timeline.
- **Why-not for a WME:** given a pattern that the developer expected in working memory, the debugger lists the rules whose actions could create it and shows the match state of each.
- **Edit and reload:** a rule can be edited in the view and re-entered with `sp`; the change is also written to its source file when the developer asks.

![Rules and why-not mockup](mockups/rules.png)

*Figure 4. Rule view for a rule that never fired: match counts per condition, the failing condition with its closest WMEs, and a why-not query for a WME. Below, the bindings and firing history of another rule.*

## Decision timeline, breakpoints and history

The debugger records every decision's working-memory changes, selected operators and firings, so any earlier decision can be inspected after the run has moved on; with Soar-Rust linked in, the agent itself can also be stepped back.

**Timeline**

- One column per decision, with lanes for each goal-stack level: operator names, impasses as markers, substates as bars.
- Breakpoint hits, output commands and errors marked on the strip.
- A density lane (firings per decision) shows where the agent works hardest.
- Dragging the cursor to an earlier decision sets every view to that decision: the trace scrolls there, and the inspector shows working memory as it was, rebuilt from the recorded changes.

**Breakpoints** (tested by the core after each phase or decision, through SML events)

| Kind | Example |
| --- | --- |
| Decision | stop at decision 2,493 |
| Operator selected | `go-to`, or any operator in a substate |
| Rule fires | `thor-soar*apply*operator*external*perform-action*argument3*no-handle3` |
| WME pattern appears or disappears | `(<s> ^failed-operator <f>)` |
| Impasse | state no-change at depth 3 or more |
| Output command or input change | any output-link command |
| Count | the same operator selected 10 times in a row |

**Stepping back**

- **With an SML kernel (Soar 9.6):** looking back only. Past state is rebuilt for viewing; to continue from it, the debugger can reset with `init-soar` and re-run to that decision, which is exact only when the environment is deterministic.
- **With Soar-Rust linked in:** the core takes snapshots every N decisions and replays from the nearest one, so step back and continue from any earlier decision.
- **With Soar-Rust over SML (0.0.7 and later):** the kernel keeps the snapshots itself (its `snapshot` command: on, restore, list), so an installed or attached Soar-Rust steps back the same way. "Start Soar-Rust" starts the newest installed `soar-sml`, so a new Soar-Rust release needs no new debugger; the linked-in copy is the fallback.

![Timeline and breakpoints mockup](mockups/timeline.png)

*Figure 5. Timeline of a Thor-Soar run, looking back at decision 2,412 while the agent is stopped at 2,493. A repeated-operator breakpoint caught a state no-change loop after an output error.*

## Long-term memories, learning and statistics

These views appear only when the connected kernel has the module, so a kernel built without episodic memory, RL or chunking shows only the views it has.

| View | Shows | Built on |
| --- | --- | --- |
| Semantic memory | LTIs as a browsable tree or graph; retrievals and stores per decision on the timeline; a query box | `smem --print`, `smem --query`, smem trace |
| Episodic memory | Episodes by number beside the decision timeline; the retrieved episode next to the cue | `epmem --print`, epmem trace |
| Reinforcement learning | Numeric preference values per RL rule, plotted over decisions | `rl` commands, `print --rl` |
| Chunking | Each learned chunk with its `explain` record: the substate result, the instantiations and the conditions it was built from | `explain` |
| Statistics | Decisions, firings and time per phase; firings per rule; working-memory size over time | `stats`, `firing-counts` |

A run summary (decisions, firings, time, halt or failure reason) can be saved with each run, which makes regression runs comparable across library versions.

## Implementation language and architecture

Recommendation: a Rust core with a TypeScript user interface, packaged as a desktop application with Tauri 2. Rust handles the kernel connection, the trace and history store and breakpoint tests, where speed and memory matter; TypeScript handles the views, where mature libraries for virtualized lists, trees, graphs and code editing already exist.

Reasons:

- **Soar-Rust is in Rust.** The core can link Soar-Rust as a library, which is what makes true stepping back possible, and the two projects share types and tests.
- **Large traces.** A Rust core can index millions of trace records and WME changes on disk and serve only what is on screen.
- **One code base for all three platforms.** Tauri builds small native installers for Windows, macOS and Linux with no Java runtime; the same interface can be served to a browser for debugging an agent on a remote machine.
- **Claude can build and maintain it.** Rust and TypeScript are both languages Claude writes well, which suits the staged-session approach used for Soar-Rust.

| Option | For | Against |
| --- | --- | --- |
| **Rust core + TypeScript UI (Tauri 2)** | Fast core, links Soar-Rust, modern views, small installers, browser mode | Two languages; SML protocol must be written in Rust |
| Java + JavaFX | Continuity with the current debugger and the Java SML bindings | No link to Soar-Rust; weaker libraries for graphs and editors; needs a Java runtime |
| Python + Qt | Quick to write; Python SML bindings exist | Slow for large traces and history; packaging is awkward |
| TypeScript + Electron | Same UI as the recommendation | Large installers; Node core is slower for traces; no direct Soar-Rust link |
| C++ + Qt | Links the Soar 9.6 kernel directly | Slowest to build and change; no direct Soar-Rust link |

The core speaks SML over its socket protocol, so it attaches to Soar 9.6 kernels and to Soar-Rust's SML server like the Java debugger does. Two choices were made to keep the core independent of any one kernel:

- A **kernel adapter** layer with two implementations: SML (any running kernel, local or remote; with Soar-Rust 0.0.7 and later the kernel keeps snapshots for stepping back) and embedded Soar-Rust (in the same process, with snapshots).
- An **event store** that records the XML trace, WME changes, firings and decisions as typed records, which every view reads; views never parse trace text.
- A **client protocol** between the core and its user interface that follows the Debug Adapter Protocol for run control, breakpoints, the goal stack and working memory, with added requests for the trace, timeline and task panel. The standalone debugger is the first client; Visual Soar and, later, IDEs such as VS Code can be others.

![Debugger architecture: 3 layers, 2 kernel adapters](mockups/architecture.png)

Views never talk to a kernel directly: switching from Soar 9.6 to Soar-Rust changes only the adapter.

## Staged development plan

The debugger can be built in seven stages, each usable on its own, so it can replace the Java debugger for daily work after stage 2.

1. **Console.** SML connection to Soar 9.6 and Soar-Rust, the core's client protocol, the interaction window, the structured trace with folding, filters and search, run controls, several agents.
2. **State.** Working-memory inspector with change marks, goal stack, operator preferences, task panel, linked selection.
3. **Rules.** Rule browser with source files, rule view with match counts and the failing condition, instantiations, firing history, why-not for a WME, in-place rule edits, opening Visual Soar at a rule's file and line.
4. **Time.** Event store on disk, decision timeline, looking back at earlier decisions, conditional breakpoints.
5. **Memories and learning.** Semantic and episodic memory browsers, RL values, chunk explanations, statistics and run summaries.
6. **Soar-Rust embedded.** In-process Soar-Rust with snapshots, true stepping back and continuing.
7. **Other IDEs (later).** A VS Code extension, and other DAP clients, attached to the same core.

Decisions (10 December 2026):

- **Kernel:** the SML adapter is built against Soar 9.6 while Soar-Rust's SML server is written, and the debugger is tested on both.
- **Task panel configuration:** the conventions file lives in the Soar library and is versioned with the conventions it describes.
- **Task panel deferred (12 December 2026):** the task panel and conventions-file support were taken out of the debugger until the library's conventions file exists; the work is on the to-do list.
- **Desireds panel (22 December 2026):** the left column shows the desireds of one state below the goal stack: the state last clicked, or the lowest that has any. It reads the form in the library's World-Conventions (L8) directly, with no conventions file.
- **Standalone debugger:** the debugger remains a standalone application and the main tool for running and inspecting agents.
- **Rule editing:** single rules are edited in place; larger edits open Visual Soar at the rule's file and line.
- **Other IDEs:** not built now, but kept possible: the core's protocol follows the Debug Adapter Protocol, so VS Code and other IDEs can later attach to the same core.
- **Repository:** johnlaird/Soar-Debugger on GitHub, private until it is ready to share.
- **Tracking:** debugger work has its own claude.ai project with its own to-do Sheet, separate from the Soar and Soar-Rust projects.

---

Assisted by Claude.
