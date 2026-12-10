# Soar Debugger

A new standalone debugger for Soar agents, to replace the Soar Java Debugger. It keeps the interaction window and trace, and adds linked views of working memory, the goal stack, rule matches and a decision timeline with history and conditional breakpoints.

Status: design. No code yet.

## Design

- [Design proposal](docs/design/design-proposal.md): goals, views, architecture, implementation language and staged plan.
- [Mockups](docs/design/mockups): five screen mockups and an architecture diagram. The HTML sources and the script that renders them are in `docs/design/mockups/src`.

## Decisions so far (10 December 2026)

- Rust core with a TypeScript user interface, packaged with Tauri 2.
- The core connects to Soar 9.6 kernels and to Soar-Lite through SML; Soar-Lite can also be linked in directly.
- The core's client protocol follows the Debug Adapter Protocol, so Visual Soar and, later, IDEs such as VS Code can attach to it. The standalone debugger remains the main tool.
- The task panel's conventions file lives in the Soar library.

Assisted by Claude.
