# Soar Debugger

A new standalone debugger for Soar agents, to replace the Soar Java Debugger. It keeps the interaction window and trace, and adds linked views of working memory, the goal stack, rule matches and a decision timeline with history and conditional breakpoints.

Status: project skeleton. The app builds and runs against a fake kernel; stage 1 (Console) is next.

## Layout

| Path | What it is |
| --- | --- |
| `crates/core` | The debugger core (Rust library): kernel adapters, the client protocol (Debug Adapter Protocol messages) and client sessions |
| `crates/server` | `soar-debug-server`, the core without a user interface, speaking the protocol over stdio or TCP (`--port N`), for Visual Soar and IDEs |
| `app` | The standalone debugger: a React + TypeScript UI (Vite) in `app/src`, and the Tauri 2 shell that links the core in `app/src-tauri` |
| `docs/design` | Design proposal and mockups |

Until the SML adapter is written in stage 1, the core uses a fake kernel with one agent, `soar1`, that echoes commands and counts decisions.

## Building

You need Rust (stable, 1.85 or later), Node.js 22 and, on Linux, the WebView libraries:

```sh
sudo apt-get install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf
```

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

## Design

- [Design proposal](docs/design/design-proposal.md): goals, views, architecture, implementation language and staged plan.
- [Mockups](docs/design/mockups): five screen mockups and an architecture diagram. The HTML sources and the script that renders them are in `docs/design/mockups/src`.

## Decisions so far (10 December 2026)

- Rust core with a TypeScript user interface, packaged with Tauri 2.
- The core connects to Soar 9.6 kernels and to Soar-Lite through SML; Soar-Lite can also be linked in directly.
- The core's client protocol follows the Debug Adapter Protocol, so Visual Soar and, later, IDEs such as VS Code can attach to it. The standalone debugger remains the main tool.
- The task panel's conventions file lives in the Soar library.

Assisted by Claude.
