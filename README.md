# Soar Debugger

A new standalone debugger for Soar agents, to replace the Soar Java Debugger. It keeps the interaction window and trace, and adds linked views of working memory, the goal stack, rule matches and a decision timeline with history and conditional breakpoints.

Status: stage 4 (Time). The debugger attaches to Soar 9.6 kernels over SML, or starts one, and has the interaction window, the structured trace and run controls for several agents (stage 1); the working-memory inspector, goal stack, operator preferences and task panel (stage 2); and a Rules layout with a rule browser by source file, match counts with the failing condition and its closest WMEs, current instantiations with bindings, firing history, why-not for a WME, in-place rule edits written back to the source file, stop-on-fire and opening Visual Soar (stage 3); and a decision timeline backed by an on-disk history of every decision's working-memory changes, looking back at earlier decisions in every view, re-running to a decision, and conditional breakpoints on decisions, operators, rules, WME patterns, impasses, output, input and repeated operators (stage 4). Stage 5 (Memories and learning) is next.

## Layout

| Path | What it is |
| --- | --- |
| `crates/core` | The debugger core (Rust library): kernel adapters (SML, and a fake kernel), the structured trace, the client protocol (Debug Adapter Protocol messages) and client sessions |
| `crates/server` | `soar-debug-server`, the core without a user interface, speaking the protocol over stdio or TCP (`--port N`), for Visual Soar and IDEs |
| `app` | The standalone debugger: a React + TypeScript UI (Vite) in `app/src`, and the Tauri 2 shell that links the core in `app/src-tauri` |
| `docs/design` | Design proposal and mockups |

## Using it

The debugger opens on a connect panel with four choices:

- **Attach to a running kernel**: any Soar 9.6 kernel that listens for SML connections (an environment, a program that creates its kernel with a listener, or the Java debugger's kernel), on port 12121 unless the kernel says otherwise. Soar-Lite works the same way once its SML server is ready.
- **Start a kernel**: runs Soar's command-line program (`soar`, from a Soar 9.6 release or build) as `soar -l -p PORT`, attaches to it, and optionally sources an agent file. Disconnecting or closing the debugger stops it.
- **Run Soar-Lite inside the debugger**: Soar-Lite linked into the debugger itself, which keeps snapshots of the agent (every 50 decisions, and whenever a run starts after a command changed it), so it can step back.
- **Use the demo kernel**: a fake kernel with one agent, for trying the debugger without Soar.

Then:

- **Run controls**: step a phase, step a decision, run N decisions, run, stop; a watch-level menu; the decision counter and a running light.
- **Stepping back** (embedded Soar-Lite only): *Step back* puts the agent back one decision, *Back* goes to the latest earlier breakpoint hit (or as far as the snapshots go), and *Go back to here* in the timeline's look-back bar restores any earlier decision. The agent is then exactly as it was at the end of that decision, random choices included, so running on continues from there; the timeline drops what came after, and the trace keeps it below a "Stepped back" line. Kernels reached over SML offer *Re-run to here (init-soar)* instead.
- **Agents**: one tab per agent in the kernel; `+` creates another. Each agent has its own trace and prompt.
- **Interaction window**: commands typed at the prompt run in the selected agent and their output joins the trace. History persists across sessions (Up and Down, Ctrl+R to search). Tab completes command names, rule names (after `print`, `matches`, `excise` and similar) and identifiers seen in the trace. An `sp` with open braces continues on the next line, with highlighting and bracket matching. Commands typed while the agent runs wait for the next stop (except `stop-soar` and its aliases).
- **Trace**: built from Soar's XML trace, one record per line. Lines fold by decision, by substate (a substate's whole search folds to one line), by phase and by firing; each line can also be folded by hand. Kind filters (decisions, phases, firings, WM changes, preferences, print, messages, commands) change the view, not the record. Search by text, rule, operator or identifier, with next and previous hits; a hit inside a fold unfolds it. Identifiers show their WMEs on hover and print on click; rule names in firings print the rule; `file.soar:12` locations in errors open the file. Export writes the visible trace to a text file in your home folder. Only the visible part of the trace is sent to the view, so long traces scroll like short ones.

`soar-debug-server` offers the same core to other clients (Visual Soar, IDEs) over stdio or TCP; the requests and events are listed in `crates/core/src/session.rs`.

## Building

You need Rust (stable, 1.85 or later), Node.js 22 and, on Linux, the WebView libraries:

```sh
sudo apt-get install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf
```

The core links Soar-Lite from its private repository (johnlaird/Soar-Lite-Rust), so cargo needs read access to it: `.cargo/config.toml` makes cargo fetch with `git`, so your usual GitHub credentials apply. CI uses the `SOAR_LITE_TOKEN` secret.

Then:

```sh
cd app
npm install
npm run tauri dev      # run the debugger with live reload
npm run tauri build    # build installers into target/release/bundle
```

Checks, as CI runs them on Windows, macOS and Linux:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace          # plain `cargo test` skips the app crate, which needs the WebView libraries
cd app && npm run lint && npm run typecheck && npm test
```

The app crate embeds the built UI, so run `npm run build` in `app` once before `cargo` commands that include it.

The SML adapter is also tested against a real Soar 9.6 kernel. Build Soar's command-line program (`cmake -S Soar -B build -G Ninja -DCMAKE_BUILD_TYPE=Release -DCLI=ON && cmake --build build`, which puts it in `Soar/out/soar`), then:

```sh
SOAR_BIN=/path/to/Soar/out/soar cargo test -p soar-debugger-core --test sml_soar
```

Without `SOAR_BIN` that test is skipped. CI builds Soar 9.6.5 and runs it.

## Design

- [Design proposal](docs/design/design-proposal.md): goals, views, architecture, implementation language and staged plan.
- [Mockups](docs/design/mockups): five screen mockups and an architecture diagram. The HTML sources and the script that renders them are in `docs/design/mockups/src`.

## Decisions so far (10 December 2026)

- Rust core with a TypeScript user interface, packaged with Tauri 2.
- The core connects to Soar 9.6 kernels and to Soar-Lite through SML; Soar-Lite can also be linked in directly.
- The core's client protocol follows the Debug Adapter Protocol, so Visual Soar and, later, IDEs such as VS Code can attach to it. The standalone debugger remains the main tool.
- The task panel's conventions file lives in the Soar library.

Assisted by Claude.
