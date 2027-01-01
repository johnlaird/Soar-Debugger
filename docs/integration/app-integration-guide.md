# Using the Soar Debugger and Soar-Rust with your Soar application

*For developers of Soar applications such as DroneSoar and THOR-Soar. Covers Soar Debugger 0.2.1 and Soar-Rust 0.0.8 (December 2026).*

This guide explains how to debug an application's Soar agent with the new Soar Debugger, and how to run the agent on Soar-Rust in place of Soar 9.6 (CSoar). You can do either one alone: the debugger works with CSoar, and Soar-Rust works without the debugger.

## Contents

1. Which setup to use
2. Installing
3. Setup A: your application on CSoar, debugged with the Soar Debugger
4. Setup B: your application on Soar-Rust, over SML
5. Setup C: Python applications on Soar-Rust in-process
6. Replacing SpawnDebugger
7. Stepping back and checkpoints with an application
8. Differences between Soar-Rust and Soar 9.6 that matter to applications
9. Troubleshooting
10. Worked examples: DroneSoar (Java) and THOR-Soar (Python)

## 1. Which setup to use

| Setup | Kernel | Change to your application | Debugger | Step back |
| --- | --- | --- | --- | --- |
| **A** | CSoar (Soar 9.6), in your application as now | None, if it already creates its kernel with a listener port (the default). | Started by your application's SpawnDebugger (0.2.1 and later), or attach to your application's port | No |
| **B** | Soar-Rust's `soar-sml`, a separate program | Connect with `CreateRemoteConnection` instead of creating a kernel (a few lines) | Attach to `soar-sml`'s port | Yes, agent only |
| **C** | Soar-Rust in-process (Python only) | None: put Soar-Rust's `python` folder on `PYTHONPATH` | Not available | No |

Use **A** to start using the new debugger with no risk to your application. Use **B** to try Soar-Rust with the debugger, including stepping back. Use **C** for the fastest Soar-Rust runs from Python when you don't need a debugger.

In every setup, the debugger and your application are two SML clients of the same kernel. Your application keeps feeding input and reading output; the debugger watches the trace, reads working memory and can stop and start runs. A run the debugger starts sends your application the same events (update, output, run events) as a run your application starts.

## 2. Installing

### The Soar Debugger 0.2.1

Download it from the [Soar Debugger releases page](https://github.com/johnlaird/Soar-Debugger/releases/tag/v0.2.1):

| System | File |
| --- | --- |
| Windows | the `_x64-setup.exe` installer (or the `.msi`) |
| Linux (Ubuntu 24.04 or later, Debian) | the `.deb`: `sudo apt install ./<file>.deb` |
| Linux (Fedora, RHEL) | the `.rpm` |
| Linux (any) | the `.AppImage` (bundles its WebView) |
| macOS | the `.dmg` (Apple Silicon, unsigned: right-click the app and choose **Open** the first time) |

The [user manual](https://github.com/johnlaird/Soar-Debugger/blob/main/docs/manual/user-manual.md) is in the repository and attached to the release as a PDF.

### Soar-Rust 0.1.0

Soar-Rust builds are on the [Soar-Rust releases page](https://github.com/Center-for-Integrated-Cognition/Soar-Rust/releases/latest) and in the `releases/` folder of the [Soar-Rust repository](https://github.com/Center-for-Integrated-Cognition/Soar-Rust/tree/main/releases): `soar-rust-0.1.0-windows-x86_64.zip` and `soar-rust-0.1.0-linux-x86_64.tar.gz` (glibc 2.34 or later: Ubuntu 22.04, Debian 12, RHEL 9 or newer). There is no macOS build yet. Each unpacks to a `SoarRust` folder:

| File | What it is |
| --- | --- |
| `soar-sml` (`soar-sml.exe`) | The Soar-Rust kernel as a program that SML clients connect to over a socket, like a Soar 9.6 kernel made with `CreateKernelInNewThread(port)` |
| `soar-rust` (`soar-rust.exe`) | Command line, like SoarCLI |
| `python/` | An in-process Python module with the names of Soar's Python SML interface (setup C) |
| `README.txt` | How Soar-Rust connects to other programs and how it differs from 9.6.6. Read it. |

Unpack it in a folder whose name mentions Soar (for example `Documents\Soar\soar-rust-0.1.0-windows-x86_64`), or set the environment variable `SOAR_RUST_HOME` to the `SoarRust` folder. Then the debugger's **Start Soar-Rust** button finds it, and picks the newest version when there are several. Windows may warn the first time `soar-sml.exe` runs, because it is not code-signed.

There is no libSoar shared library and no Java, C++ or C# client library in Soar-Rust. Applications in those languages keep the SML client library of their Soar 9.6 installation (`sml.jar`, ClientSML) and use it to talk to `soar-sml` over a socket (setup B).

## 3. Setup A: your application on CSoar, debugged with the Soar Debugger

Your application already runs a CSoar kernel. If it creates the kernel with a listener port, the debugger can attach to it:

- Java: `Kernel.CreateKernelInNewThread(12121)` (or `CreateKernelInNewThread()`, which uses the default port 12121)
- C++: `Kernel::CreateKernelInNewThread(port)`
- Python: `sml.Kernel.CreateKernelInNewThread()`

Steps:

If your application calls SpawnDebugger, Soar Debugger 0.2.1 and later can be started that way instead: see section 6, and skip these steps.

1. Turn off your application's SpawnDebugger (see section 6), so it doesn't start the Java debugger and wait for it.
2. Start your application.
3. Start the Soar Debugger. On its connect panel, under **Attach to a running kernel**, enter host `127.0.0.1` and your port (12121 by default) and press **Attach**. The debugger remembers the host and port for next time.
4. Your agents appear as tabs. Agents your application creates later appear as they are created.

To debug from the first decision, have your application wait before it starts running (for example a "start running" setting that is off, or a key press), attach, and then press **Run** or **Decision** in the debugger. Your application's input and output handlers run as usual.

What works when attached: the trace, run controls, working memory, preferences, rules (including editing a rule in place and "why didn't it fire?"), the decision timeline and looking back, breakpoints, Fast Execution, the memory views, statistics and datamap checking. What doesn't: stepping back (CSoar can't) and checkpoints (an attached kernel may have had input the debugger never saw).

Closing or disconnecting the debugger leaves your application and its kernel running. If your application shuts its kernel down, the debugger says so and returns to the connect panel.

## 4. Setup B: your application on Soar-Rust, over SML

Here Soar-Rust's `soar-sml` is the kernel, and both your application and the debugger connect to it as clients. Your application's code changes in one place: where it creates the kernel.

### 4.1 Start soar-sml

```
soar-sml --port 12121
```

Options: `--port N` (default 12121); `--agent NAME` creates an agent, and `--source FILE` after it sources a file into that agent. Both can be repeated for several agents. With no `--agent`, the kernel starts empty and your application creates its agents as it does now (`CreateAgent`, then sourcing its rules).

`soar-sml` prints `soar-sml listening on port 12121` when it is ready. It listens on all network interfaces with no authentication, as Soar's own kernel does; use it on a trusted network.

### 4.2 Connect your application

Replace the call that creates the kernel with one that connects to `soar-sml`. Everything after it (creating agents, input and output links, output handlers, update and run events, `ExecuteCommandLine`, client RHS functions) works as with a Soar 9.6 kernel.

**Java** (with the `sml.jar` from your Soar 9.6 installation):

```java
// Before: Kernel kernel = Kernel.CreateKernelInNewThread(12121);
Kernel kernel = Kernel.CreateRemoteConnection(true, "localhost", 12121);
if (kernel.HadError()) {
    throw new IllegalStateException("Can't reach soar-sml on port 12121: " + kernel.GetLastErrorDescription());
}
```

The first argument says the client and kernel share a file system, so file paths in `source` commands mean the same thing to both. A setting in your application's configuration that chooses between the two calls makes it easy to switch back and forth.

**C++** (with ClientSML from your Soar 9.6 installation):

```cpp
sml::Kernel* kernel = sml::Kernel::CreateRemoteConnection(true, "localhost", 12121);
if (kernel->HadError()) { /* soar-sml isn't running on that port */ }
```

**Python** (with Soar 9.6's own `Python_sml_ClientInterface` on `PYTHONPATH`, not Soar-Rust's `python` folder, which has no remote connection):

```python
kernel = sml.Kernel.CreateRemoteConnection(True, "localhost", 12121)
```

With **pysoarlib**, set `remote_connection = true` in the agent's config file. pysoarlib then connects to port 12121 and uses the kernel's **first existing agent** (`GetAgentByIndex(0)`) without sourcing anything, so start `soar-sml` with the agent and its files: `soar-sml --port 12121 --agent soar1 --source path/to/agent.soar`. Settings pysoarlib would apply when it creates the agent itself (such as `smem --set database memory`) are then up to your agent file.

Soar-Rust's README reports that the protocol is tested with the Java debugger and Soar's Python client (including pysoarlib). The Java, C++ and C# client libraries use the same protocol but had not been tried directly with 0.0.7, so check your application's first run carefully.

### 4.3 Attach the debugger

Attach to `127.0.0.1` and port 12121, as in setup A. You can attach before or after your application connects; agents created later appear as tabs. The status bar shows the kernel's version, for example *Soar-Rust 0.1.0*, and **Step back** and **Back** appear beside the decision timeline.

To debug an agent without its application (for example, to look at its rules or run it on fixed input), the debugger's **Start Soar-Rust** button starts the newest installed `soar-sml` itself, sources the agent file you choose, and supports checkpoints too. An application can't connect to that kernel, because the debugger picks a free port of its own.

### 4.4 Shutting down

`soar-sml` runs until it is stopped (Ctrl-C) or a client sends it `shutdown`. If your application calls `kernel.Shutdown()` on its remote connection, expect `soar-sml` to exit too, so start it again for the next run (or use a small script that starts `soar-sml`, then your application). To keep `soar-sml` running between runs of your application, leave out the `Shutdown()` call when it is connected remotely.

## 5. Setup C: Python applications on Soar-Rust in-process

Soar-Rust's `python` folder holds a native module (64-bit Python 3.8 or later) with the same names as Soar's Python SML interface. Code written for `import Python_sml_ClientInterface as sml`, pysoarlib included, runs unchanged:

```
set PYTHONPATH=C:\path\to\SoarRust\python        (Windows)
export PYTHONPATH=/path/to/SoarRust/python       (Linux)
```

Remove Soar 9.6's own `bin`/`lib` folder from `PYTHONPATH` so the two modules are not mixed. This is the fastest way to run Soar-Rust (no socket), but it has no listener: no `CreateRemoteConnection`, no XML trace events, no production events and no SpawnDebugger, so the Soar Debugger can't attach. To debug a Python application on Soar-Rust, use setup B with Soar 9.6's Python module.

## 6. Replacing SpawnDebugger

Many applications start the Java debugger with `agent.SpawnDebugger(port)` and then wait until an SML connection named `java-debugger` reports that it is `ready`. SpawnDebugger always runs `java -jar SoarJavaDebugger.jar -remote -port N -agent NAME` (`java.exe` on Windows). It looks for `SoarJavaDebugger.jar` first in the folder your application runs from, then in `SOAR_HOME`, then in the folder of Soar's library, unless you give the jar's path as a second argument.

**With Soar Debugger 0.2.1 and later,** SpawnDebugger can start the Soar Debugger with no change to your application:

1. Install the Soar Debugger. It comes with a small `SoarJavaDebugger.jar` (3.5 KB), installed next to its program: on Windows `%LOCALAPPDATA%\Soar Debugger\` (`.exe` installer) or `C:\Program Files\Soar Debugger\` (`.msi`); on Linux `/usr/lib/Soar Debugger/`. It is also a download on the releases page.
2. Copy that jar into the folder your application runs from, so SpawnDebugger finds it before the Java debugger's jar. Or pass its path: `agent.SpawnDebugger(port, "C:/path/to/SoarJavaDebugger.jar")`.
3. Keep Java on the `PATH` (SpawnDebugger runs `java`).
4. Start your application as usual. The jar starts the Soar Debugger with the same options; the debugger attaches to your application's kernel at that port, shows that agent, and names its connection `java-debugger` with status `ready`, so your application stops waiting and goes on.

The jar finds the debugger next to itself, where the installers put it, or on the `PATH`. To use another copy (for example the Linux AppImage), set the environment variable `SOAR_DEBUGGER` to its program. To go back to the Java debugger, remove the copied jar from your application's folder.

This works with CSoar (setup A) and with Soar-Rust's `soar-sml` when your application connects with `CreateRemoteConnection` (setup B): SpawnDebugger's port is then `soar-sml`'s. It was tested on Linux with Soar 9.6.5 and Soar-Rust 0.0.7, from a C++ application that spawns the debugger and waits for `java-debugger`; Windows has not been tried yet.

You can also start the debugger by hand with the same options: `soar-debugger-app -remote -port 12121 -agent soar` (`-ip HOST` for a kernel on another computer).

**With Soar Debugger 0.2.0,** spawning doesn't work: 0.2.0 takes no command-line options and doesn't report itself as `java-debugger`, so an application that spawns it waits forever. Turn SpawnDebugger off in your application (for example a `spawn_debuggers` setting, or `spawn_debugger = false` in pysoarlib), start your application, and attach the debugger by hand (section 3 or 4.3).

## 7. Stepping back and checkpoints with an application

**Stepping back** needs Soar-Rust 0.0.7 or later (setup B). The debugger turns on the kernel's `snapshot` command for each agent (a snapshot every 50 decisions and whenever a run starts after a command changed the agent, keeping up to 200), and restores the agent from the nearest snapshot, then runs it on silently to the decision you asked for. Random choices are part of the snapshot, so the same decisions follow.

The limit to keep in mind: **stepping back rewinds the agent, not your application.**

- Your environment (the simulator, robot or game) stays where it is. The debugger can't rewind it.
- Input your application added between snapshots is not replayed. Decisions re-run from a snapshot see the input-link as it was in that snapshot, not the input your application gave at the time.
- When you run on after stepping back, your application's next input update reflects the world as it is now, which may not match the agent's restored state.

So stepping back is most useful for looking at the agent's own reasoning (why it chose an operator, what a rule matched) at an earlier decision. Treat anything that depends on input after a step back with suspicion, and restart the application to get a faithful re-run.

**Checkpoints** (saving an agent to a file to resume later) are available only for kernels the debugger started itself, not for attached kernels, because the debugger can't see or replay your application's input.

## 8. Differences between Soar-Rust and Soar 9.6 that matter to applications

Soar-Rust 0.1.0 is a preview, not an official Soar release. On everything compared (Soar's test suite, SoarSuite's agents, task families with and without learning, and a pysoarlib THOR-style program) it makes the same decisions and firings as Soar 9.6.6. What can matter to an application:

- **Databases.** smem and epmem in memory behave as in 9.6.6. With `database file`, Soar-Rust uses its own file format: it can't open Soar 9.6 `.sqlite` databases, and Soar can't open its files. Move semantic knowledge as text (`smem --add` in a `.soar` file, or `smem --export`).
- **Some settings default differently.** Since 0.1.0, agents that learn with RL use eligibility traces (`rl --set eligibility-trace-decay-rate 0.8`; 0 in Soar), so they learn other values, and chunks over semantic memory keep their links to it and test which memory a cue named (`chunk add-ltm-links on`, `chunk smem-cue-tests on`). `chunk merge-justifications on`, `multi-attributes --whole-file on`, `rete value-joins on` and `levels fast on` are as in 0.0.8. With `rete value-joins` on, rules that fire in the same wave can fire in a different order from 9.6.6, so a random choice among tied operators can come out differently. Section 3 of the Soar-Rust manual lists the commands that restore 9.6.6's behaviour.
- **Version text.** `version` and `stats` name Soar-Rust, not Soar 9.6.6. The SML protocol version it reports is 9.6.50.
- **Speed.** Kernel time is usually about 0.7 to 0.8 of 9.6.6's with the default settings; loading large rule sets takes about as long as in 9.6.6. Over a socket (setup B), each SML call costs a round trip, as with any remote kernel.
- **Chunk explanations** (`explain`) work since Soar-Rust 0.1.0. With an older one, the debugger's chunk explanation view shows only the chunk's rule.
- **Platforms.** Windows x86-64 and Linux x86-64 only.
- **Several agents** in one `soar-sml` share one random-number generator, as in 9.6.6; a plain `run` runs every agent, using 9.6.6's run scheduler.

The full list is in the `README.txt` that comes with each Soar-Rust build. Report problems, with the agent and the commands that show them, to the Soar-Rust maintainers.

## 9. Troubleshooting

| Symptom | Likely cause and fix |
| --- | --- |
| The debugger can't attach ("connection refused") | Nothing is listening on that port yet. Start your application (setup A) or `soar-sml` (setup B) first, and check the port. |
| Your application hangs at start-up | It is waiting for a debugger named `java-debugger`. With Soar Debugger 0.2.0, turn SpawnDebugger off; with later builds, check that SpawnDebugger finds the Soar Debugger's `SoarJavaDebugger.jar` and that `java` is on the `PATH` (section 6). |
| `CreateRemoteConnection` fails | `soar-sml` isn't running, is on another port, or another program already holds the port (`soar-sml: cannot listen on port ...`). |
| The agent ran before you attached | Make your application wait before running, then start runs from the debugger. |
| No **Step back** button | The kernel is CSoar or a Soar-Rust older than 0.0.7. |
| pysoarlib finds no agent with `remote_connection = true` | Start `soar-sml` with `--agent NAME --source FILE`. pysoarlib uses the first existing agent and does not create one. |
| `ImportError` or odd behaviour in Python | Both Soar 9.6's and Soar-Rust's Python modules are on `PYTHONPATH`. Keep only one. |
| Windows warns about `soar-sml.exe` | It isn't code-signed. Choose **More info**, then **Run anyway**. |
| The debugger's trace pauses or the app slows down | The trace costs time on every event. Use **Fast Execution**, or a lower watch level, for long runs. |

## 10. Worked examples

### DroneSoar (Java)

DroneSoar creates its kernel with `Kernel.CreateKernelInNewThread(12121)` and, when `soar.spawn_debuggers` (in the scenario file) or an entity's `spawn-debugger` is true, calls `agent.SpawnDebugger(12121)` and waits for `java-debugger`.

- **Setup A (CSoar):** with Soar Debugger 0.2.1 or later, copy the Soar Debugger's `SoarJavaDebugger.jar` into `Johns-DroneSoar/` (the folder the `.bat` files run from), keep `spawn_debuggers = true`, and start DroneSoar: each spawned debugger attaches to port 12121 and shows its entity's agent. With 0.2.0, set `spawn_debuggers = false` (and any per-entity `spawn-debugger` to false), start DroneSoar with its `.bat` file, then attach the Soar Debugger to `127.0.0.1:12121`.
- **Setup B (Soar-Rust):** start `soar-sml.exe --port 12121` first. In DroneSoar's kernel set-up, replace `Kernel.CreateKernelInNewThread(12121)` with `Kernel.CreateRemoteConnection(true, "localhost", 12121)`. DroneSoar's `SoarConfig` has a commented-out `remote` setting that is a natural place to choose between the two. DroneSoar creates its agents and sources its rules as before. Then attach the debugger to port 12121.

### THOR-Soar (Python, pysoarlib)

- **Setup A (CSoar):** keep `spawn_debugger = false` in the agent's config, start THOR-Soar, and attach the Soar Debugger to port 12121 (pysoarlib creates its kernel with `CreateKernelInNewThread()`, which listens on 12121).
- **Setup B (Soar-Rust with the debugger):** start `soar-sml --port 12121 --agent soar1 --source path/to/agent.soar`, set `remote_connection = true` in the config, keep Soar 9.6's Python module on `PYTHONPATH`, start THOR-Soar, and attach the debugger.
- **Setup C (Soar-Rust, fastest, no debugger):** put `SoarRust/python` on `PYTHONPATH` in place of Soar 9.6's module and run THOR-Soar unchanged. Soar-Rust's agents run in their own thread, with output handlers, `init-soar`, exec RHS functions and SVS input and queries, as pysoarlib expects.
