# Soar Debugger User Manual

This manual explains how to use the Soar debugger: how it connects to Soar and what each part of the window shows.

## Contents

1. [How the debugger works](#1-how-the-debugger-works)
2. [Starting: the connect panel](#2-starting-the-connect-panel)
3. [The main window](#3-the-main-window)
4. [Running and stepping](#4-running-and-stepping)
5. [Loading files](#5-loading-files)
6. [The interaction window, command buttons and trace](#6-the-interaction-window-command-buttons-and-trace)
7. [State stack, working memory and preferences](#7-state-stack-working-memory-and-preferences)
8. [Rules](#8-rules)
9. [Time: the timeline, looking back and breakpoints](#9-time-the-timeline-looking-back-and-breakpoints)
10. [Stepping back (Soar-Rust)](#10-stepping-back-soar-rust)
11. [Memories and learning](#11-memories-and-learning)
12. [Where the debugger keeps things](#12-where-the-debugger-keeps-things)
13. [Checkpoints: saving an agent to resume later](#13-checkpoints-saving-an-agent-to-resume-later)
14. [The datamap: checking working memory and coverage](#14-the-datamap-checking-working-memory-and-coverage)

## 1. How the debugger works

The debugger has two parts:

- The **core** (written in Rust) talks to Soar. It sends commands, receives Soar's XML trace, keeps a record of every decision, tests breakpoints and answers questions such as "what is in working memory?" or "why didn't this rule fire?".
- The **window** (the user interface) shows what the core reports and sends it your requests.

The core can reach two kinds of kernel:

| Kernel | How the core reaches it | Can step back? |
| --- | --- | --- |
| **CSoar** (regular Soar 9.6, written in C++) | Over SML, Soar's network protocol. The debugger either starts Soar's `soar` program or attaches to a kernel that is already running. | No. It can re-run to a decision instead (with `init-soar`). |
| **Soar-Rust** (Soar in Rust, still in development) | Over SML: the debugger starts the newest Soar-Rust installed on your computer (its `soar-sml` program), or attaches to one that is running. A copy is also built into the debugger, for when none is installed. | Yes: Soar-Rust 0.0.7 and later keep snapshots of the agent in the kernel, and the built-in copy keeps them in the debugger. |

Everything you see comes from the same few sources: the commands you run, Soar's trace, and working memory as Soar reports it after each stop. The debugger records each decision's working-memory changes on disk, which is what lets you look back at earlier decisions.

## 2. Starting: the connect panel

When the debugger opens, it shows the connect panel. Its first row starts a kernel (CSoar or Soar-Rust); below it is the agent to load, and last, attaching to a kernel that is already running.

**Start CSoar.** Runs regular Soar 9.6 and attaches to it. The field names Soar's command-line program. Set it once:

- **Program…** picks the program itself (`soar.exe` on Windows, `soar` on macOS and Linux), or
- **Folder…** picks the Soar install folder; the debugger looks for the program in that folder, its `bin` folder and its `out` folder.

The debugger remembers your choice. When you disconnect or close the debugger, the Soar it started stops too.

**Start Soar-Rust.** Starts Soar-Rust, attaches to it and sources the agent file. Soar-Rust has reinforcement learning, working-memory activation, episodic memory, chunking and SVS, and you can step back. It is still in development.

- Leave the field empty and the debugger starts the **newest Soar-Rust installed** on your computer, so a new Soar-Rust release is used as soon as you unpack it, with no new debugger. It looks for the `soar-sml` program (`soar-sml.exe` on Windows) in the folder named by the `SOAR_RUST_HOME` environment variable, on the `PATH`, and in folders whose names mention Soar (two levels down) in your home folder, Downloads, Desktop, Documents, GitHub and OneDrive folders and Program Files. Of those it finds, it picks the highest version (from the `README.txt` that a release has beside the program, or from a folder name such as `soar-rust-0.0.7-windows-x86_64`).
- Or name one: **Program…** picks `soar-sml` itself, and **Folder…** picks the Soar-Rust folder (the program is looked for in it, in its `SoarRust` folder, its `bin` folder and its `target/release` folder). The debugger remembers your choice.
- **Use the copy built into the debugger instead** runs the Soar-Rust built into the debugger. The debugger uses it as well when it finds no Soar-Rust installed.

The kernel's name and version show in the status bar (for example *Soar-Rust 0.0.7*, or *Soar-Rust 0.0.7 (embedded)* for the built-in copy). Stepping back needs Soar-Rust 0.0.7 or later; with an older one the step-back buttons don't appear. When you disconnect or close the debugger, the Soar-Rust it started stops too.

**Agent to load.** The file sourced into the kernel you start with one of the buttons above. Type a path, or press **Browse…** to pick a `.soar` file in the system's file dialog. Leave it empty to start with an empty agent. The debugger remembers it.

**Resume from a checkpoint.** Starts a kernel from a checkpoint file saved in an earlier run and puts the agent back where it was (section 13).

**Attach to a running kernel.** Connects to a kernel that is already listening for SML connections: an environment that created its kernel with a listener, a kernel that another tool (such as the Java debugger) started, or Soar-Rust's `soar-sml` program. Give the host and port (12121 is Soar's default). With Soar-Rust 0.0.7 or later you can step back here too (section 10).

**Started by your application (SpawnDebugger).** An application that calls `agent.SpawnDebugger(port)` can start the Soar Debugger in place of the Java debugger, with no change to the application. SpawnDebugger always runs `java -jar SoarJavaDebugger.jar -remote -port N -agent NAME`, so the debugger comes with a small `SoarJavaDebugger.jar` that starts the Soar Debugger with those options. It is installed next to the debugger's program (on Windows, `%LOCALAPPDATA%\Soar Debugger\SoarJavaDebugger.jar` for the `.exe` installer, `C:\Program Files\Soar Debugger\` for the `.msi`; on Linux, `/usr/lib/Soar Debugger/`) and is also a download on the release page. To use it, either:

- copy it into the folder your application runs from (SpawnDebugger looks there first, before `SOAR_HOME` and the folder of Soar's library), or
- give its path to SpawnDebugger: `agent.SpawnDebugger(port, "C:/path/to/SoarJavaDebugger.jar")`.

Java must be on the `PATH` (SpawnDebugger runs `java`). The jar finds the debugger next to itself, where the installers put it, or on the `PATH`; set the `SOAR_DEBUGGER` environment variable to the debugger's program to use another copy (for example an AppImage). The debugger opens, attaches to the application's kernel at that port, shows that agent, and names its connection `java-debugger` with status `ready`, which is what the application waits for. This works with CSoar and with Soar-Rust's `soar-sml` (when the application uses `CreateRemoteConnection`).

The debugger itself takes the Java debugger's options, so you can also start it by hand that way: `soar-debugger-app -remote -port 12121 -agent soar` (`-ip HOST` for another computer). Options it doesn't use, such as `-maximize`, are listed in a notice and otherwise ignored.

## 3. The main window

The toolbar is one line across the top. It has:

- the **layout switch**: **Run** (trace, state and timeline), **Rules**, **Memories**, **Datamap** (section 14) and **Settings** (what the trace shows, section 6, how deep the inspector prints, section 7, and the appearance, below);
- one **tab per agent**, and **+** to create an agent;
- **Checkpoint…**, to save the agent to a file and resume from it in a later run (section 13; only for a kernel the debugger started);
- the **decision counter**, a running light and the kernel's name;
- **Disconnect**.

The **commands bar** holds the run controls (section 4) on the left and, on the right, the **Watch…** level, **Source…** (section 5) and your command buttons (section 6). In the Run layout it sits between the three middle panes and the decision timeline; in the other layouts it is at the bottom of the window.

In the Run layout, the left column holds the state stack; the centre holds the trace and the prompt; the right column holds the working-memory inspector, the preferences and the rule matches; the footer holds the breakpoints and the decision timeline.

**Resizing the panes.** Drag the bar between the left column and the centre, or between the centre and the right column, to make the columns wider or narrower; drag the bar above the footer to make the three middle panes taller or shorter. The bars light up blue under the pointer. They also move with the arrow keys once clicked (Shift for bigger steps), and a double-click puts back the default sizes. The sizes are kept for the next session.

**Appearance.** The **Appearance** section of the Settings layout (a menu on the connect panel) sets:

- the **background** colour behind and around the panels: Slate (the default), three light rust tones (Light rust, Pale rust, Terracotta), Sand, Sage, Sky or Lavender; the panels themselves stay white so text keeps its contrast;
- the **font** for the interface and the **trace font** (a monospaced font for the trace, prompt and rules);
- the **font size**, from 11 to 20 points; everything scales with it, trace lines included.

Changes apply at once and are saved in the configuration file, `~/.soar-debugger/settings.json` (on Windows, `C:\Users\<you>\.soar-debugger\settings.json`), under `appearance`. **Reset to defaults** goes back to Slate, the system fonts and size 13. The other choices in the Settings layout are saved in the same file: **New agents start at** (`startupWatch`), **Also show** (`alsoShow`), **Fold** (`fold`) and **Print depth** (`printDepth`).

Everything is linked by one selection: clicking an identifier in the trace, the state stack or the inspector selects it everywhere. Clicking a rule's name anywhere (the trace, the inspector, the preferences, the rule matches, the memories and statistics, the datamap issues) opens that rule in the Rules layout.

## 4. Running and stepping

| Control | What it does |
| --- | --- |
| **init-soar** | Reinitializes the agent. |
| **Phase** | Runs one phase. |
| **Decision** | Runs one decision. |
| **Run** | Runs until a breakpoint, a `halt` or **Stop**. |
| **Stop** | Stops a run. |
| **Run N** | Runs N decisions (type N in the box beside it). |
| **Fast Execution** | A switch, green while on. It turns off everything that slows a run: the trace, the decision timeline and its recording, breakpoints and per-stop memory sampling. Runs then go about as fast as Soar does without the debugger. See below. |
| **Watch…** | Sets Soar's watch level (0 to 5), which decides how much of the trace is shown. The Settings layout sets each part separately (section 6). |
| **◀◀ Back**, **◀ Step back** | In the decision timeline's header, after the phases. Soar-Rust started from the connect panel only; see section 10. |

You can also type any Soar command at the prompt, such as `run 10` or `run -p 1`.

**Fast Execution.** Use it to get an agent quickly to the point you care about, or to time a long run. While it is on:

- Soar traces nothing and sends the debugger no trace events. The trace shows only the agent's own output (`write`), messages, your commands and each run's summary. Watch-level changes are kept and come back when Fast Execution is turned off.
- Nothing is recorded, so the timeline doesn't grow, and the **record** switch is greyed out. Breakpoints don't stop the agent, and the built-in Soar-Rust takes no snapshots during the run, so **Step back** can't return to a decision inside a fast run. It can still go back to decisions before it, and those stay exact.
- **Stop** still works. After a stop, the state stack, working memory and statistics show the agent as it is then.

Turning it off brings back your trace settings and starts recording again from that point. The timeline shows a gap where the fast run was. On a small test agent, 5,000 decisions took about 0.04 s with Fast Execution on, about the same as Soar alone, and about 1 s with it off.

## 5. Loading files

Press **Source…** in the commands bar, pick a `.soar` file in the dialog, and the debugger runs `source` on it in the current agent. The dialog opens in the folder you last loaded from. You can still type `source path/to/file.soar` at the prompt.

Paths with spaces and Windows paths are handled for you: the debugger passes the path to Soar with forward slashes, and in braces when it has spaces.

## 6. The interaction window, command buttons and trace

**The prompt.** Commands you type run in the selected agent, and their output joins the trace. Up and Down step through your command history, which is kept between sessions; Ctrl+R searches it. Tab completes command names, rule names and identifiers. A rule (`sp {...`) can be typed over several lines; the prompt waits until the braces close. Commands typed while the agent runs wait until it stops (except `stop-soar`).

**Command buttons.** At the right of the commands bar is a row of buttons that each run Soar commands, like the buttons in the Java debugger. The debugger starts with a few (the state stack, `matches`, `stats`). To change them, press **Edit buttons**:

- edit a button's **label** and its **command**; a command can hold several lines, and each line runs in turn;
- press **×** to remove a button;
- press **+ Add button** to add one;
- press **Done** to go back to using them.

The buttons are kept between sessions.

**The trace.** Built from Soar's XML trace, one line per record. You can fold it by decision, by substate (a whole substate search folds to one line), by phase and by rule firing (in Settings), or fold any line by hand. What the trace shows is set in the **Settings** layout. Its **Watch** section shows the agent's watch settings (decisions, phases, firings, working-memory changes, preferences) and the watch level they amount to. They are set by the `watch` command: typing `watch 3` at the prompt ticks decisions, phases and firings there, and ticking a box there runs the matching `trace` command (such as `trace -p`) in the agent. Soar starts at watch 1, so by default the trace shows decisions and the commands you type. The ticked boxes belong to the agent and are not saved; to begin every session at another level, set **New agents start at**. The debugger then runs that `watch` command in each agent it finds at watch 1 when it connects or the agent is created. An agent whose files set another level keeps it. Watch settings change what is shown, not what is recorded. **Also show** turns the lines that watch does not govern (print output, messages, commands) on or off, and **Fold** folds the trace by substate, decision, phase or rule firing. Search finds text, rules, operators or identifiers; a hit inside a fold unfolds it. Hovering over an identifier shows its WMEs; clicking prints it. Clicking a rule name opens it in the Rules layout. A `file.soar:12` location in an error opens the file. **Export** writes the visible trace to a text file.

## 7. State stack, working memory and preferences

**State stack.** One row per state, marked `S:`, with its impasse and its selected operator (`O:`). Hovering over `S:` shows the decision where the state started; clicking it shows that line in the trace. Selecting a state roots the inspector there; selecting an operator shows its preferences.

**Working-memory inspector.** Working memory as a tree you expand in place, or as a graph around the selected identifier (the **Graph** button). In the graph, clicking an identifier centres the graph on it; the identifiers that point to it stand to its left with dashed borders, so clicking one of those goes back up. **‹ Back** returns to the identifier shown before, in the graph and in the tree. When you click an identifier, the tree opens to the **Print depth** set in the Settings layout, counted as in `print --depth`: 1 shows only the identifier's own WMEs, and 2 (the default) also those of the identifiers they point to. An identifier that appears more than once is opened only where it comes first, and very large structures (over 2,000 lines) stop opening by themselves; ▸ and ▾ open and close any level by hand. WMEs added in the last decision are marked green; removed ones are struck through in red. Each WME shows its support (o- or i-) and the rule that made it. You can pin identifiers (such as the input link) so they stay in view, filter by attribute, and search with a pattern such as `(<s> ^desired.object <o>)`.

**Preferences.** Every candidate operator with its preferences (acceptable, best, better, indifferent, reject, numeric) and the rules that made them, so a tie or a conflict shows its cause.

**Rule matches.** The third inspector tab shows how the selected rule matches now. It shows the rule you last opened (from the trace, the inspector or the preferences), or type a rule's name and press **Show**. If it matches, one instantiation is shown whole, each condition beside the WME that matched it, with ◀ ▶ to page through the others ("Instantiation 2 of 4"). If it doesn't match, a partial match shows each condition matched so far and the condition where matching stops (highlighted); a blocked negation says so. Click an identifier to show it in working memory. The rule's name, or **Open in Rules**, opens the rule in the Rules layout. Matches are read from the kernel at each stop, so while looking back at an earlier decision they still show the present.

## 8. Rules

The **Rules** layout answers "why didn't this rule fire?".

- **Rule browser:** every rule, grouped by the file it came from, filterable by name and type (propose, apply, elaborate, chunk, justification), with firing counts. **never fired** shows only the rules that have not fired.
  CSoar reports each rule's file itself. Soar-Rust cannot yet, so the debugger finds the file by reading the files it sourced (the agent file and every file that sources, following `pushd`, `popd` and `cd`). A rule loaded some other way, such as by a `source` the environment ran, shows no file.
- **Rule view:** the rule's text beside its match counts per condition. The first condition that fails is marked, with the working-memory elements that come closest to matching it.
- **Instantiations:** for a rule that matches, each match with its variable bindings.
- **Firing history:** the decisions where the rule fired, linked to the trace and the timeline.
- **Why-not:** type a pattern you expected in working memory; the debugger lists the rules that could create it and shows how far each one matches.
- **Edit:** press **Edit**, change the rule, then **Enter in agent** (re-enters it with `sp`) or **Enter and save to file** (also writes it back to its source file). For larger edits, **Visual Soar** opens your Visual Soar project and tells you the rule's file and line (set the Visual Soar program once in the field beside it). Visual Soar cannot yet open at a line by itself.
- **Stop on fire:** sets a breakpoint on the rule.

## 9. Time: the timeline, looking back and breakpoints

**Recording.** While the **record** switch is on (it is on by default), the core records each decision's working-memory changes, operators and firings in a history on disk. Nothing is recorded during Fast Execution (section 4).

**The timeline** in the footer has one column per decision, with lanes for each level of the state stack (operators, impasses as markers, substates as bars), marks for breakpoint hits, output and errors, and a density lane showing where the agent works hardest. A run longer than the timeline is not squeezed to fit: use the scroll bar under the lanes to reach the earlier decisions. The timeline follows the latest decision until you scroll back; **Latest**, which appears in the header then, returns to it.

**The timeline's header** has, from left: the phase strip (below); **◀◀ Back** and **◀ Step back** (Soar-Rust only); **Display**, how many decisions fit across the timeline at a time (20 to 5,000; 50 at first), **Latest** (while scrolled back) and **marks per decision**; and the **record** switch. The row of decision numbers above the lanes is labelled **decision**.

**The phase strip** shows the five phases of Soar's decision cycle (Input, Propose, Decide, Apply, Output) joined by arrows, with a loop from Output back to Input, and marks with ▶ the phase the agent will run next. Propose and Apply are the elaboration phases, where rules fire in waves until quiescence. A run by decisions stops before Apply (Soar's default stop phase); **Phase** moves the mark one phase on. Hover over a phase for what happens in it.

**Looking back.** Click an earlier decision on the timeline. Every view (trace, state stack, inspector) shows the agent as it was then, rebuilt from the history; a bar says which decision you are looking at, with buttons to move between decisions and to return to now. With CSoar, **Re-run to here (init-soar)** runs the agent again from the start to that decision.

**Breakpoints.** In the breakpoints panel, **+ Add** stops the agent on: a decision number, an operator being selected, a rule firing, a WME pattern appearing or disappearing, an impasse, output, input, or an operator repeating. Breakpoints are kept between sessions.

## 10. Stepping back (Soar-Rust)

With Soar-Rust, the agent's snapshots are kept every 50 decisions, and whenever a run starts after a command changed the agent, so the debugger can put the agent back exactly as it was, random choices included. Soar-Rust 0.0.7 and later keep them in the kernel itself (its `snapshot` command), so this works with an installed Soar-Rust and when you attach to one; the built-in copy keeps them in the debugger. Older Soar-Rust releases and CSoar can't step back.

When an environment feeds the agent input (for example DroneSoar, attached over SML), stepping back puts the agent back but not the environment: decisions run again from a snapshot see the input of that snapshot, not the input the environment gave at the time.

- **◀ Step back** puts the agent back one decision.
- **◀◀ Back** goes back to the latest earlier breakpoint hit, or as far as the snapshots go.
- **Go back to here**, in the look-back bar, restores any earlier decision.

Running on continues from there. The timeline drops what came after; the trace keeps it below a "Stepped back" line.

## 11. Memories and learning

The **Memories** layout has a tab for each memory the kernel has; tabs for modules the kernel lacks are hidden. The debugger asks the kernel which modules it has, so this works the same for CSoar and Soar-Rust.

- **Semantic memory:** the long-term identifiers as a tree.
- **Episodic memory:** stored episodes, and their working memory.
- **Reinforcement learning:** RL rules and their values, with a chart of how the values change over decisions.
- **Chunking:** learned chunks and their explanations. Explanations exist only for chunks learned after **Record explanations of new chunks** is on (Soar's `explain all on`), so turn it on before running. Soar-Rust cannot explain chunks yet; there the tab says so and shows each chunk's rule.
- **Statistics:** decision and firing counts, time per phase, firings per rule (click a rule to open it), and two graphs:
  - **Msec per decision:** the kernel's CPU time per decision, measured between stops (each stop is a point; step or run in smaller pieces for more points).
  - **Rule firings and tokens:** rule firings per decision (every decision when the history is recorded, otherwise between stops), against the rete's tokens on their own scale.
    - **Soar-Rust** counts its live rete tokens at the end of every decision, so the graph shows **Rete tokens** for every decision, however long the runs between stops. (On a long run the graph is thinned to 2,000 points, each showing the highest count in its stretch, so peaks stay visible.) The counts come from Soar-Rust's per-cycle table (`stats --track`), which the debugger turns on before the agent's first run and empties at each stop after reading it, so `stats --cycle` at the prompt shows only the decisions since the last stop. If you turn tracking off yourself (`stats --stop-track`), the graph stops there. Going back in time drops the counts of the decisions that are run again.
    - **CSoar** has no token counts; the graph shows the size of its token memory in KB at each stop instead: the `token` pool in Soar's `stats -m`. Release builds of Soar grow it in whole blocks (32 KB), so it rises in steps.

  **Save run summary** saves a labelled summary of the run so runs can be compared.

## 12. Where the debugger keeps things

| What | Where |
| --- | --- |
| The Settings layout's choices (appearance, starting watch level, also show, fold, print depth) | The configuration file, `~/.soar-debugger/settings.json` |
| Pane sizes, command history, command buttons, breakpoints, the agent file and Soar program | The window's local storage; kept between sessions |
| Decision history | A file on disk for the session |
| Run summaries | `~/.soar-debugger/runs` (your home folder) |
| Checkpoints | Files you choose with **Checkpoint…** |
| Datamap | Read from the Visual Soar project; the debugger never changes it |
| `SoarJavaDebugger.jar` (for SpawnDebugger) | Installed next to the debugger's program (section 2) |

## 13. Checkpoints: saving an agent to resume later

**Checkpoint…** in the toolbar saves the current agent, as it is now, to a file you choose. In a later run, **Resume from a checkpoint** on the connect panel starts the same kind of kernel (CSoar uses the program set under **Start CSoar**), puts the agent back at the saved decision and phase, and stops there. You can then run on, look at its state, or save another checkpoint.

**How it works.** None of the kernels can write their state to a file, so a checkpoint is a recipe: the files sourced, the rules edited and the commands typed (each with the decision and phase at which it happened), the random seed and the working directory. Resuming replays that recipe with the trace off, so it takes about as long as running the agent to that point without tracing. Working memory, timetags and later random choices come out exactly as they were. For CSoar and an installed Soar-Rust, the debugger gives each agent it starts a random seed of its own (with `srand`) so that the run can be repeated; the built-in Soar-Rust always starts from the same seed.

**Limits.**

- Only agents in a kernel the debugger started (Start CSoar or Soar-Rust) can be checkpointed. An attached kernel may have had input from an environment that the debugger never saw, so **Checkpoint…** is not shown.
- The agent's files must be unchanged. The checkpoint records a fingerprint of each file it sourced and warns when one has changed (files that those files source are not checked).
- Semantic or episodic memory kept in a database file is read as it is when you resume, so it can differ. The debugger warns when the agent set such a file.
- One agent per checkpoint. The timeline starts at the restored decision; with Soar-Rust you can still step back before it, because the replay keeps snapshots.
- The file is JSON (`format: soar-debugger-checkpoint`), so you can read what it will replay.

## 14. The datamap: checking working memory and coverage

A Visual Soar project has a **datamap**: what working memory should look like, state by state. The **Datamap** layout compares it with what the agent actually puts in working memory as it runs.

**Loading a project.** When you source a file that is part of a Visual Soar project, the debugger loads that project's datamap by itself. It looks for a `.vsa.json` (or an older `.vsa` with its `.dm` file) in the file's folder or in a folder above it. You can also load one with **Choose a project…** in the Datamap layout, load another one with **Load another…**, or turn checking off with **Stop checking**. The left column shows the project and how many of its rules the debugger read. The debugger only reads the project and never changes it.

**Issues.** Every WME is checked as soon as the agent makes it. It is listed when:

- its attribute is **not in the datamap** where it appears, such as `^colour` on a state whose datamap has no `^colour`; or
- its value is the **wrong value**: the wrong type, outside an integer or float range, or not one of an enumeration's values. The issue says what the datamap expects, such as "an integer from 0 to 9".

Each issue shows where it happened (for example `top state ^io.input-link ^sensor`, or `process-column substate ^digit1`), the values seen, and **who made the WME**: the rule that created it, or **the environment** for WMEs that arrived on the input link without a rule. Click the rule to open it in the Rules layout, the example WME to select its identifier in the Run layout, or a decision number to look back at that decision. Repeats of the same problem are counted on one line, with the first and last decision.

Things to know:

- A substate is checked against the datamap of the operator that led to it (a high-level operator in Visual Soar), or against an impasse node such as `Impasse__Operator_Tie`. A substate with no datamap of its own is named at the top of the list and is not checked.
- WMEs the architecture makes, such as the state's own links and memory results, are never flagged.
- Checking needs the kernel to report WME changes and preferences. While a datamap is loaded the debugger turns these on in the kernel; your own trace settings still decide what the trace shows. This makes runs somewhat slower. Nothing is checked during **Fast Execution**.
- **Clear** forgets the issues and the coverage counts so far. `init-soar` keeps them, so you can collect several runs together.
- It works with CSoar and Soar-Rust.

**Coverage.** The Coverage tab works like code coverage for the datamap. It counts every attribute in the datamap (leaving out the memory links `^epmem`, `^smem` and `^reward-link`, and `^superstate` and `^top-state`) and lists:

- **Tested by rules but never created:** rule conditions wait for these, but nothing made them. A rule may be unable to fire, or the test environment may never produce that input.
- **Created but never tested:** the agent makes these, but no rule reads them.
- **Never created and never tested:** parts of the datamap nothing has used yet.
- **Enumerated values never seen:** values the datamap allows that no WME has had. Values that rules test are underlined.

"Created" counts what working memory held since the datamap was loaded or last reset. **Reset** starts the count again, as for a new test run. "Tested" comes from reading the conditions of the project's rules. Operators are named by their `^name`, as in `^operator(add-ten).name`. Comments from the datamap are shown beside the paths.

