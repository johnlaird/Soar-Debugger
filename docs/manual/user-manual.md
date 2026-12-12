# Soar Debugger User Manual

This manual explains how to use the Soar debugger: how it connects to Soar, what each part of the window shows, and how to set up the task panel with a conventions file.

## Contents

1. [How the debugger works](#1-how-the-debugger-works)
2. [Starting: the connect panel](#2-starting-the-connect-panel)
3. [The main window](#3-the-main-window)
4. [Running and stepping](#4-running-and-stepping)
5. [Loading files](#5-loading-files)
6. [The interaction window, command buttons and trace](#6-the-interaction-window-command-buttons-and-trace)
7. [Goal stack, working memory and preferences](#7-goal-stack-working-memory-and-preferences)
8. [The task panel and its conventions file](#8-the-task-panel-and-its-conventions-file)
9. [Rules](#9-rules)
10. [Time: the timeline, looking back and breakpoints](#10-time-the-timeline-looking-back-and-breakpoints)
11. [Stepping back (Soar-Rust and Soar-Rust-Lite)](#11-stepping-back-soar-rust-and-soar-rust-lite)
12. [Memories and learning](#12-memories-and-learning)
13. [Where the debugger keeps things](#13-where-the-debugger-keeps-things)
14. [Checkpoints: saving an agent to resume later](#14-checkpoints-saving-an-agent-to-resume-later)

## 1. How the debugger works

The debugger has two parts:

- The **core** (written in Rust) talks to Soar. It sends commands, receives Soar's XML trace, keeps a record of every decision, tests breakpoints and answers questions such as "what is in working memory?" or "why didn't this rule fire?".
- The **window** (the user interface) shows what the core reports and sends it your requests.

The core can reach three kinds of kernel:

| Kernel | How the core reaches it | Can step back? |
| --- | --- | --- |
| **CSoar** (regular Soar 9.6, written in C++) | Over SML, Soar's network protocol. The debugger either starts Soar's `soar` program or attaches to a kernel that is already running. | No. It can re-run to a decision instead (with `init-soar`). |
| **Soar-Rust** (Soar in Rust, still in development) | Linked into the debugger itself, so it runs inside the same program. It can also run on its own and be attached to over SML. | Yes, when linked in: the debugger keeps snapshots of the agent. |
| **Soar-Rust-Lite** (Soar-Rust without reinforcement learning, working-memory activation, episodic memory, chunking or SVS; formerly Soar-Lite) | Linked into the debugger, like Soar-Rust, or attached to over SML. | Yes, when linked in. |

Everything you see comes from the same few sources: the commands you run, Soar's trace, and working memory as Soar reports it after each stop. The debugger records each decision's working-memory changes on disk, which is what lets you look back at earlier decisions.

## 2. Starting: the connect panel

When the debugger opens, it shows the connect panel. Its first row starts a kernel (CSoar, Soar-Rust or Soar-Rust-Lite); below it is the agent to load, and last, attaching to a kernel that is already running.

**Start CSoar.** Runs regular Soar 9.6 and attaches to it. The field names Soar's command-line program. Set it once:

- **Program…** picks the program itself (`soar.exe` on Windows, `soar` on macOS and Linux), or
- **Folder…** picks the Soar install folder; the debugger looks for the program in that folder, its `bin` folder and its `out` folder.

The debugger remembers your choice. When you disconnect or close the debugger, the Soar it started stops too.

**Start Soar-Rust.** Runs Soar-Rust inside the debugger and sources the agent file. Soar-Rust has reinforcement learning, working-memory activation, episodic memory, chunking and SVS, and you can step back. It is still in development.

**Start Soar-Rust-Lite.** Runs Soar-Rust-Lite inside the debugger and sources the agent file. You can step back here too. The epmem, rl and chunk commands are accepted (so agents written for Soar still load) but do nothing.

**Agent to load.** The file sourced into the kernel you start with one of the buttons above. Type a path, or press **Browse…** to pick a `.soar` file in the system's file dialog. Leave it empty to start with an empty agent. The debugger remembers it.

**Resume from a checkpoint.** Starts a kernel from a checkpoint file saved in an earlier run and puts the agent back where it was (section 14).

**Attach to a running kernel.** Connects to a kernel that is already listening for SML connections: an environment that created its kernel with a listener, a kernel that another tool (such as the Java debugger) started, or Soar-Rust's or Soar-Rust-Lite's `soar-sml` program. Give the host and port (12121 is Soar's default).

## 3. The main window

The toolbar runs across the top. It has:

- the **layout switch**: **Run** (trace, state and timeline), **Rules** and **Memories**;
- one **tab per agent**, and **+** to create an agent;
- the **run controls** (section 4);
- **Source…**, to load a file (section 5);
- **Checkpoint…**, to save the agent to a file and resume from it in a later run (section 14; only for a kernel the debugger started);
- the **decision counter**, a running light and the kernel's name;
- **Appearance**, to change colours and fonts (below);
- **Disconnect**.

In the Run layout, the left column holds the goal stack and the task panel; the centre holds the trace, the prompt and your command buttons; the right column holds the working-memory inspector, the preferences and the rule matches; the footer holds the breakpoints and the decision timeline.

**Appearance.** The **Appearance** menu (also on the connect panel) sets:

- the **background** colour behind and around the panels: Slate (the default), three light rust tones (Light rust, Pale rust, Terracotta), Sand, Sage, Sky or Lavender; the panels themselves stay white so text keeps its contrast;
- the **font** for the interface and the **trace font** (a monospaced font for the trace, prompt and rules);
- the **font size**, from 11 to 20 points; everything scales with it, trace lines included.

Changes apply at once and are saved in the configuration file, `~/.soar-debugger/settings.json` (on Windows, `C:\Users\<you>\.soar-debugger\settings.json`), under `appearance`. **Reset to defaults** goes back to Slate, the system fonts and size 13.

Everything is linked by one selection: clicking an identifier in the trace, the goal stack, the task panel or the inspector selects it everywhere.

## 4. Running and stepping

| Control | What it does |
| --- | --- |
| **Step phase** | Runs one phase. |
| **Step decision** | Runs one decision. |
| **Run N** | Runs N decisions (type N in the box beside it). |
| **Run** | Runs until a breakpoint, a `halt` or **Stop**. |
| **Stop** | Stops a run. |
| **Watch…** | Sets Soar's watch level (0 to 5), which decides how much of the trace is shown. |
| **◀ Step back**, **◀◀ Back** | Soar-Rust and Soar-Rust-Lite started from the connect panel only; see section 11. |

You can also type any Soar command at the prompt, such as `run 10` or `run -p 1`.

## 5. Loading files

Press **Source…** in the toolbar, pick a `.soar` file in the dialog, and the debugger runs `source` on it in the current agent. The dialog opens in the folder you last loaded from. You can still type `source path/to/file.soar` at the prompt.

Paths with spaces and Windows paths are handled for you: the debugger passes the path to Soar with forward slashes, and in braces when it has spaces.

## 6. The interaction window, command buttons and trace

**The prompt.** Commands you type run in the selected agent, and their output joins the trace. Up and Down step through your command history, which is kept between sessions; Ctrl+R searches it. Tab completes command names, rule names and identifiers. A rule (`sp {...`) can be typed over several lines; the prompt waits until the braces close. Commands typed while the agent runs wait until it stops (except `stop-soar`).

**Command buttons.** Below the prompt is a row of buttons that each run Soar commands, like the buttons in the Java debugger. The debugger starts with a few (`init-soar`, the goal stack, `matches`, `stats`). To change them, press **Edit buttons**:

- edit a button's **label** and its **command**; a command can hold several lines, and each line runs in turn;
- press **×** to remove a button;
- press **+ Add button** to add one;
- press **Done** to go back to using them.

The buttons are kept between sessions.

**The trace.** Built from Soar's XML trace, one line per record. You can fold it by decision, by substate (a whole substate search folds to one line), by phase and by rule firing, or fold any line by hand. The kind filters (decisions, phases, firings, working-memory changes, preferences, print output, messages, commands) change what is shown, not what is recorded. Search finds text, rules, operators or identifiers; a hit inside a fold unfolds it. Hovering over an identifier shows its WMEs; clicking prints it. Clicking a rule name opens it in the Rules layout. A `file.soar:12` location in an error opens the file. **Export** writes the visible trace to a text file.

## 7. Goal stack, working memory and preferences

**Goal stack.** One row per state: its impasse, its selected operator and the decision where it started. Selecting a state roots the inspector there; selecting an operator shows its preferences.

**Working-memory inspector.** Working memory as a tree you expand in place, or as a graph around the selected identifier. WMEs added in the last decision are marked green; removed ones are struck through in red. Each WME shows its support (o- or i-) and the rule that made it. You can pin identifiers (such as the input link) so they stay in view, filter by attribute, and search with a pattern such as `(<s> ^desired.object <o>)`.

**Preferences.** Every candidate operator with its preferences (acceptable, best, better, indifferent, reject, numeric) and the rules that made them, so a tie or a conflict shows its cause.

**Rule matches.** The third inspector tab shows how the selected rule matches now. It shows the rule you last opened (from the trace, the inspector or the preferences), or type a rule's name and press **Show**. If it matches, one instantiation is shown whole, each condition beside the WME that matched it, with ◀ ▶ to page through the others ("Instantiation 2 of 4"). If it doesn't match, a partial match shows each condition matched so far and the condition where matching stops (highlighted); a blocked negation says so. Click an identifier to show it in working memory. **Open in Rules** opens the rule in the Rules layout. Matches are read from the kernel at each stop, so while looking back at an earlier decision they still show the present.

## 8. The task panel and its conventions file

### What the task panel is for

Agents written with the Soar library's conventions keep their task bookkeeping in working memory under agreed names: the desired states an agent works towards, operators it has rejected or that failed, errors on the output link, and so on. The task panel collects those items from every state in the goal stack and shows them in one place, so you can see at a glance what the agent is trying to do and what has gone wrong, without searching working memory.

For example, the panel might show:

```
Desireds
  S1  D12  achieved
      ^object B3 ^on B2
  S7  D40  standing
      ^count 3
Rejected operators
  S7  O88
      ^name go-to ^target L4
```

Each item shows the state it was found in, the item's identifier or value (click it to select it everywhere), any marks, and the item's own attributes on one line. Sections with nothing in them are hidden. When you look back at an earlier decision (section 10), the task panel shows that decision too.

### The conventions file

The debugger does not hard-wire the conventions. It reads them from a **conventions file**: a small JSON file that lists the sections of the panel and where in working memory each one looks. Change the file, and the panel shows other conventions, without changing the debugger.

The file has this shape:

```json
{
  "sections": [
    {
      "label": "Desireds",
      "path": "desired",
      "scope": "all",
      "marks": [
        { "attribute": "achieved", "label": "achieved" },
        { "attribute": "standing", "label": "standing" }
      ]
    },
    { "label": "Rejected operators", "path": "rejected-operator", "scope": "all" },
    { "label": "Failed operators", "path": "failed-operator", "scope": "all" },
    { "label": "Output errors", "path": "io.output-link.error", "scope": "top" },
    { "label": "Stuck waits", "path": "stuck-wait-count", "scope": "all" }
  ]
}
```

Each section has:

| Field | Meaning |
| --- | --- |
| `label` | The heading shown in the panel. |
| `path` | The attribute path to follow from a state, with dots between attributes. `desired` finds every `(<s> ^desired <d>)`; `io.output-link.error` finds every `(<s> ^io <i>)`, `(<i> ^output-link <o>)`, `(<o> ^error <e>)`. Every value at the end of the path is one item. |
| `scope` | `all` looks from every state in the goal stack (the top state and each substate); `top` looks from the top state only. Optional; `all` if left out. |
| `marks` | Optional. Each mark names an `attribute`: an item that has that attribute gets the mark's `label` as a tag. In the example, a desired with `^achieved` is tagged "achieved". |

Sections appear in the order the file lists them.

### The default, and where the real file lives

The design calls for the conventions file to **live in the Soar library**, beside the rules that create these structures, so the file changes whenever the conventions change and every agent built with the library is shown the same way.

That file does not exist yet. Until it does, the debugger uses the built-in default shown above. **Its sections are guesses** at the library's names (`desired` with `achieved` and `standing`, `rejected-operator`, `failed-operator`, `io.output-link.error`, `stuck-wait-count`), so check them against the library. When the library's file is written, it should follow the format above.

### Loading a conventions file

At the bottom of the task panel, open **Conventions file**:

- **Browse…** picks a JSON file in the system's file dialog and loads it;
- **Load** loads the path typed in the box;
- **Default** goes back to the built-in default.

If the file cannot be read or is not in the format above, the panel says why and keeps the conventions it had.

## 9. Rules

The **Rules** layout answers "why didn't this rule fire?".

- **Rule browser:** every rule, grouped by the file it came from, filterable by name and type (propose, apply, elaborate, chunk, justification), with firing counts.
- **Rule view:** the rule's text beside its match counts per condition. The first condition that fails is marked, with the working-memory elements that come closest to matching it.
- **Instantiations:** for a rule that matches, each match with its variable bindings.
- **Firing history:** the decisions where the rule fired, linked to the trace and the timeline.
- **Why-not:** type a pattern you expected in working memory; the debugger lists the rules that could create it and shows how far each one matches.
- **Edit:** press **Edit**, change the rule, then **Enter in agent** (re-enters it with `sp`) or **Enter and save to file** (also writes it back to its source file). For larger edits, **Visual Soar** opens your Visual Soar project and tells you the rule's file and line (set the Visual Soar program once in the field beside it). Visual Soar cannot yet open at a line by itself.
- **Stop on fire:** sets a breakpoint on the rule.

## 10. Time: the timeline, looking back and breakpoints

**Recording.** While the **record** switch is on (it is on by default), the core records each decision's working-memory changes, operators and firings in a history on disk.

**The timeline** in the footer has one column per decision, with lanes for each level of the goal stack (operators, impasses as markers, substates as bars), marks for breakpoint hits, output and errors, and a density lane showing where the agent works hardest.

**The phase strip** beside the timeline's title shows the five phases of Soar's decision cycle (Input, Propose, Decide, Apply, Output) and marks with ▶ the phase the agent will run next. Propose and Apply are the elaboration phases, where rules fire in waves until quiescence. A run by decisions stops before Apply (Soar's default stop phase); **Step phase** moves the mark one phase on. Hover over a phase for what happens in it.

**Looking back.** Click an earlier decision on the timeline. Every view (trace, goal stack, task panel, inspector) shows the agent as it was then, rebuilt from the history; a bar says which decision you are looking at, with buttons to move between decisions and to return to now. With CSoar, **Re-run to here (init-soar)** runs the agent again from the start to that decision.

**Breakpoints.** In the breakpoints panel, **+ Add** stops the agent on: a decision number, an operator being selected, a rule firing, a WME pattern appearing or disappearing, an impasse, output, input, or an operator repeating. Breakpoints are kept between sessions.

## 11. Stepping back (Soar-Rust and Soar-Rust-Lite)

With Soar-Rust or Soar-Rust-Lite started from the connect panel, the debugger keeps snapshots of the agent (every 50 decisions, and whenever a run starts after a command changed the agent), so it can put the agent back exactly as it was, random choices included.

- **◀ Step back** puts the agent back one decision.
- **◀◀ Back** goes back to the latest earlier breakpoint hit, or as far as the snapshots go.
- **Go back to here**, in the look-back bar, restores any earlier decision.

Running on continues from there. The timeline drops what came after; the trace keeps it below a "Stepped back" line.

## 12. Memories and learning

The **Memories** layout has a tab for each memory the kernel has; tabs for modules the kernel lacks are hidden.

- **Semantic memory:** the long-term identifiers as a tree.
- **Episodic memory:** stored episodes, and their working memory.
- **Reinforcement learning:** RL rules and their values, with a chart of how the values change over decisions.
- **Chunking:** learned chunks and their explanations. Explanations exist only for chunks learned after **Record explanations of new chunks** is on (Soar's `explain all on`), so turn it on before running.
- **Statistics:** decision and firing counts, time per phase, graphs of working-memory size and of rule firings per decision over the recorded decisions, firings per rule, and **Save run summary**, which saves a labelled summary of the run so runs can be compared.

## 13. Where the debugger keeps things

| What | Where |
| --- | --- |
| Appearance (background, fonts, font size) | The configuration file, `~/.soar-debugger/settings.json` |
| Settings, command history, command buttons, breakpoints, the agent file and Soar program | The window's local storage; kept between sessions |
| Decision history | A file on disk for the session |
| Run summaries | `~/.soar-debugger/runs` (your home folder) |
| Checkpoints | Files you choose with **Checkpoint…** |
| Task panel conventions | The built-in default, or the file you load (section 8) |

## 14. Checkpoints: saving an agent to resume later

**Checkpoint…** in the toolbar saves the current agent, as it is now, to a file you choose. In a later run, **Resume from a checkpoint** on the connect panel starts the same kind of kernel (CSoar uses the program set under **Start CSoar**), puts the agent back at the saved decision and phase, and stops there. You can then run on, look at its state, or save another checkpoint.

**How it works.** None of the kernels can write their state to a file, so a checkpoint is a recipe: the files sourced, the rules edited and the commands typed (each with the decision and phase at which it happened), the random seed and the working directory. Resuming replays that recipe with the trace off, so it takes about as long as running the agent to that point without tracing. Working memory, timetags and later random choices come out exactly as they were. For CSoar, the debugger gives each agent it starts a random seed of its own (with `srand`) so that the run can be repeated; Soar-Rust and Soar-Rust-Lite always start from the same seed.

**Limits.**

- Only agents in a kernel the debugger started (Start CSoar, Soar-Rust or Soar-Rust-Lite) can be checkpointed. An attached kernel may have had input from an environment that the debugger never saw, so **Checkpoint…** is not shown.
- The agent's files must be unchanged. The checkpoint records a fingerprint of each file it sourced and warns when one has changed (files that those files source are not checked).
- Semantic or episodic memory kept in a database file is read as it is when you resume, so it can differ. The debugger warns when the agent set such a file.
- One agent per checkpoint. The timeline starts at the restored decision; with Soar-Rust or Soar-Rust-Lite you can still step back before it, because the replay keeps snapshots.
- The file is JSON (`format: soar-debugger-checkpoint`), so you can read what it will replay.
