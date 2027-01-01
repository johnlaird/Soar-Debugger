# Soar Debugger

A new standalone debugger for Soar agents, to replace the Soar Java Debugger. It keeps the interaction window and trace, and adds linked views of working memory, the goal stack, rule matches and a decision timeline with history and conditional breakpoints.

Status: stages 1 to 6 of the [design](docs/design/design-proposal.md) are done: the console and structured trace, the state inspectors, rules, the decision timeline with history and breakpoints, memories and learning, and stepping back. It also has Fast Execution, checkpoints and datamap checking. Stage 7 (VS Code and other clients) is for later.

## Download

Installers for Windows, Linux (`.deb`, `.rpm`, AppImage) and macOS are on the [Releases page](https://github.com/johnlaird/Soar-Debugger/releases/latest), together with the user manual as a PDF. The Linux builds need Ubuntu 24.04 or later (or another system with glibc 2.39+). The macOS build is for Apple Silicon and is not signed, so the first time, right-click the app and choose **Open**.

The [user manual](docs/manual/user-manual.md) is also here in the repository, with a [PDF copy](docs/manual/user-manual.pdf); `scripts/manual-pdf.sh` remakes the PDF after the manual changes.

CI does not run on pushes or pull requests. To build installers, run the **CI** workflow by hand from the Actions tab; they are attached to the run when it finishes.

To publish a new release, first run **CI** on `main` so the installers hold the latest code, then run the **Release** workflow from the Actions tab with a version tag (such as `v0.2.0`). It takes the installers from the latest successful CI run on `main` (or a run you name), attaches them and the manual, and uses `docs/releases/<tag>.md` as the release notes.

## Layout

| Path | What it is |
| --- | --- |
| `crates/core` | The debugger core (Rust library): kernel adapters (SML, and a fake kernel), the structured trace, the client protocol (Debug Adapter Protocol messages) and client sessions |
| `crates/server` | `soar-debug-server`, the core without a user interface, speaking the protocol over stdio or TCP (`--port N`), for Visual Soar and IDEs |
| `app` | The standalone debugger: a React + TypeScript UI (Vite) in `app/src`, and the Tauri 2 shell that links the core in `app/src-tauri` |
| `docs/design` | Design proposal and mockups |
| `docs/integration` | Guide for using the debugger and Soar-Rust with Soar applications |

## Using it

The [user manual](docs/manual/user-manual.md) explains the debugger in full.

To debug an application's agent (such as DroneSoar or THOR-Soar), or to run it on Soar-Rust, see the [application integration guide](docs/integration/app-integration-guide.md).

The debugger opens on a connect panel. First comes the agent file to load (Browse…), then the kernel to start: **Start CSoar** (runs Soar 9.6's `soar` program, picked once by program or install folder and remembered) or **Start Soar-Rust** (the newest one installed, or the copy linked into the debugger; it can step back). Below those are resuming from a checkpoint and **Attach to a running kernel** over SML.

Then:

- **Run controls**: step a phase, step a decision, run N decisions, run, stop; a watch-level menu; the decision counter and a running light.
- **Stepping back** (Soar-Rust only): *Step back* puts the agent back one decision, *Back* goes to the latest earlier breakpoint hit (or as far as the snapshots go), and *Go back to here* in the timeline's look-back bar restores any earlier decision. The agent is then exactly as it was at the end of that decision, random choices included, so running on continues from there; the timeline drops what came after, and the trace keeps it below a "Stepped back" line. CSoar offers *Re-run to here (init-soar)* instead.
- **Agents**: one tab per agent in the kernel; `+` creates another. Each agent has its own trace and prompt.
- **Source…** in the toolbar picks a `.soar` file in the system dialog and sources it.
- **Command buttons** below the prompt run Soar commands, like the Java debugger's; **Edit buttons** adds, edits and removes them, and they are kept between sessions.
- **Interaction window**: commands typed at the prompt run in the selected agent and their output joins the trace. History persists across sessions (Up and Down, Ctrl+R to search). Tab completes command names, rule names (after `print`, `matches`, `excise` and similar) and identifiers seen in the trace. An `sp` with open braces continues on the next line, with highlighting and bracket matching. Commands typed while the agent runs wait for the next stop (except `stop-soar` and its aliases).
- **Trace**: built from Soar's XML trace, one record per line. Lines fold by decision, by substate (a substate's whole search folds to one line), by phase and by firing; each line can also be folded by hand. Kind filters (decisions, phases, firings, WM changes, preferences, print, messages, commands) change the view, not the record. Search by text, rule, operator or identifier, with next and previous hits; a hit inside a fold unfolds it. Identifiers show their WMEs on hover and print on click; rule names in firings print the rule; `file.soar:12` locations in errors open the file. Copy puts the visible trace on the clipboard, and Export writes it to a text file in your home folder. Only the visible part of the trace is sent to the view, so long traces scroll like short ones.

`soar-debug-server` offers the same core to other clients (Visual Soar, IDEs) over stdio or TCP; the requests and events are listed in `crates/core/src/session.rs`.

## Building

You need Rust (stable, 1.85 or later), Node.js 22 and, on Linux, the WebView libraries:

```sh
sudo apt-get install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf
```

The core links Soar-Rust from its public repository, Center-for-Integrated-Cognition/Soar-Rust (formerly johnlaird/Soar-Lite-Rust), pinned to a commit in `crates/core/Cargo.toml` and built with that repository's `soar-rust` feature. The debugger's own `soar-rust` feature (on by default) links it in.

Then:

```sh
cd app
npm install
npm run tauri dev      # run the debugger with live reload
npm run tauri build    # build installers into target/release/bundle
```

Checks to run before merging (CI runs the same ones on Windows, macOS and Linux when started by hand):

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

Without `SOAR_BIN` that test is skipped. CI, when started by hand, builds Soar 9.6.5 and runs it.

## Design

- [Design proposal](docs/design/design-proposal.md): goals, views, architecture, implementation language and staged plan.
- [Mockups](docs/design/mockups): five screen mockups and an architecture diagram. The HTML sources and the script that renders them are in `docs/design/mockups/src`.

## Decisions so far (10 December 2026)

- Rust core with a TypeScript user interface, packaged with Tauri 2.
- The core connects to Soar 9.6 kernels and to Soar-Rust through SML; Soar-Rust can also be linked in directly.
- The core's client protocol follows the Debug Adapter Protocol, so Visual Soar and, later, IDEs such as VS Code can attach to it. The standalone debugger remains the main tool.
- The task panel's conventions file lives in the Soar library. (The task panel was taken out on 12 December 2026 and is on the to-do list for later.)

Assisted by Claude.
