import { useState, type FormEvent } from "react";
import { pickPath, soarPath } from "./files";

const SETTINGS_KEY = "soar-debugger.connect";

export interface ConnectSettings {
  host: string;
  port: string;
  soarPath: string;
  /** Soar-Rust's soar-sml, or a folder holding it; empty: the newest installed. */
  soarRustPath: string;
  /** Run the copy of Soar-Rust built into the debugger. */
  builtIn: boolean;
  source: string;
  checkpoint: string;
}

function load(): ConnectSettings {
  const defaults = {
    host: "127.0.0.1",
    port: "12121",
    soarPath: "soar",
    soarRustPath: "",
    builtIn: false,
    source: "",
    checkpoint: "",
  };
  try {
    const raw = localStorage.getItem(SETTINGS_KEY);
    return raw ? { ...defaults, ...(JSON.parse(raw) as Partial<ConnectSettings>) } : defaults;
  } catch {
    return defaults;
  }
}

export type ConnectRequest =
  | { command: "attach"; args: { host: string; port: number } }
  | { command: "launch"; args: { soarPath: string; source?: string } }
  | { command: "launch"; args: { kernel: EmbeddedKernel; source?: string; soarRustPath?: string; builtIn?: boolean } }
  | { command: "launch"; args: { checkpoint: string; soarPath: string } };

/**
 * Soar-Rust: the newest installed `soar-sml` (over SML), or the copy built
 * into the debugger. Both can step back.
 */
export type EmbeddedKernel = "soar-rust";

interface Props {
  busy: boolean;
  error: string | null;
  onConnect: (request: ConnectRequest) => void;
}

/**
 * Shown until the debugger is attached. The first row starts a kernel: CSoar
 * (Soar 9.6's `soar` program), or Soar-Rust (the newest installed `soar-sml`,
 * or the copy built into the debugger; both can step back). Below it is the agent those kernels load,
 * and last, attaching to a kernel that already listens for SML connections
 * (an environment, or the Java debugger's kernel).
 */
export function ConnectPanel({ busy, error, onConnect }: Props) {
  const [s, setS] = useState<ConnectSettings>(load);
  const update = (patch: Partial<ConnectSettings>) => {
    const next = { ...s, ...patch };
    setS(next);
    try {
      localStorage.setItem(SETTINGS_KEY, JSON.stringify(next));
    } catch {
      // Settings then last for this session only.
    }
  };

  const attach = (e: FormEvent) => {
    e.preventDefault();
    onConnect({ command: "attach", args: { host: s.host.trim(), port: Number(s.port) } });
  };
  const browse = async (what: "soar-file" | "checkpoint" | "program" | "folder", title: string, rust = false) => {
    const path = await pickPath(what, title);
    if (!path) return;
    if (what === "soar-file") update({ source: path });
    else if (what === "checkpoint") update({ checkpoint: path });
    else if (rust) update({ soarRustPath: path, builtIn: false });
    else update({ soarPath: path });
  };
  const resume = (e: FormEvent) => {
    e.preventDefault();
    onConnect({ command: "launch", args: { checkpoint: s.checkpoint.trim(), soarPath: s.soarPath.trim() } });
  };

  const embed = (kernel: EmbeddedKernel) => (e: FormEvent) => {
    e.preventDefault();
    const source = soarPath(s.source);
    const rustPath = (s.soarRustPath ?? "").trim();
    onConnect({
      command: "launch",
      args: {
        kernel,
        ...(source ? { source } : {}),
        ...(s.builtIn ? { builtIn: true } : rustPath ? { soarRustPath: rustPath } : {}),
      },
    });
  };
  const launch = (e: FormEvent) => {
    e.preventDefault();
    const source = soarPath(s.source);
    onConnect({
      command: "launch",
      args: { soarPath: s.soarPath.trim(), ...(source ? { source } : {}) },
    });
  };

  return (
    <div className="connect">
      <h1>Connect to Soar</h1>
      <div className="connect-row">
        <form onSubmit={launch} className="card">
          <h2>Start CSoar</h2>
          <p className="muted">
            Runs regular Soar 9.6 (its <code>soar</code> command-line program) with a listener and attaches to it.
            Pick the program, or the Soar install folder; the debugger remembers it.
          </p>
          <div className="path-row">
            <input
              aria-label="Soar program or install folder"
              value={s.soarPath}
              onChange={(e) => update({ soarPath: e.target.value })}
            />
            <button type="button" onClick={() => void browse("program", "Choose Soar's soar program")}>
              Program…
            </button>
            <button type="button" onClick={() => void browse("folder", "Choose the Soar install folder")}>
              Folder…
            </button>
          </div>
          <button type="submit" disabled={busy}>
            Start CSoar
          </button>
        </form>
        <form onSubmit={embed("soar-rust")} className="card">
          <h2>Start Soar-Rust</h2>
          <p className="muted">
            Soar in Rust, with reinforcement learning, episodic memory, chunking and SVS. Starts the newest Soar-Rust
            installed on this computer (its <code>soar-sml</code> program), or the one you pick, so a new Soar-Rust
            release needs no new debugger. With Soar-Rust 0.0.7 or later you can step back to an earlier decision and
            continue from there. Still in development.
          </p>
          <div className="path-row">
            <input
              aria-label="Soar-Rust program or folder"
              value={s.soarRustPath ?? ""}
              placeholder="newest installed soar-sml"
              disabled={s.builtIn}
              onChange={(e) => update({ soarRustPath: e.target.value })}
            />
            <button
              type="button"
              disabled={s.builtIn}
              onClick={() => void browse("program", "Choose Soar-Rust's soar-sml program", true)}
            >
              Program…
            </button>
            <button
              type="button"
              disabled={s.builtIn}
              onClick={() => void browse("folder", "Choose the Soar-Rust folder", true)}
            >
              Folder…
            </button>
          </div>
          <label className="check-row">
            <input type="checkbox" checked={s.builtIn ?? false} onChange={(e) => update({ builtIn: e.target.checked })} />
            Use the copy built into the debugger instead (also used when none is installed)
          </label>
          <button type="submit" disabled={busy}>
            Start Soar-Rust
          </button>
        </form>
      </div>
      <div className="card">
        <h2>Agent to load</h2>
        <p className="muted">
          Sourced into the kernel you start above. You can also load files later with Source….
        </p>
        <div className="path-row">
          <input
            aria-label="Source file"
            value={s.source}
            placeholder="none: start an empty agent"
            onChange={(e) => update({ source: e.target.value })}
          />
          <button type="button" onClick={() => void browse("soar-file", "Choose a Soar file to load")}>
            Browse…
          </button>
        </div>
      </div>
      <form onSubmit={resume} className="card">
        <h2>Resume from a checkpoint</h2>
        <p className="muted">
          A checkpoint saved with Checkpoint… in an earlier run. The debugger starts the same kind of kernel (CSoar
          from the program above), replays the agent to the saved decision and stops there.
        </p>
        <div className="path-row">
          <input
            aria-label="Checkpoint file"
            value={s.checkpoint}
            placeholder="a .json checkpoint file"
            onChange={(e) => update({ checkpoint: e.target.value })}
          />
          <button type="button" onClick={() => void browse("checkpoint", "Choose a checkpoint")}>
            Browse…
          </button>
          <button type="submit" disabled={busy || !s.checkpoint.trim()}>
            Resume
          </button>
        </div>
      </form>
      <form onSubmit={attach} className="card">
        <h2>Attach to a running kernel</h2>
        <p className="muted">A kernel already listening for SML connections: CSoar or Soar-Rust.</p>
        <div className="host-row">
          <label>
            Host
            <input value={s.host} onChange={(e) => update({ host: e.target.value })} />
          </label>
          <label>
            Port
            <input
              value={s.port}
              inputMode="numeric"
              onChange={(e) => update({ port: e.target.value })}
            />
          </label>
          <button type="submit" disabled={busy}>
            Attach
          </button>
        </div>
      </form>
      {busy && <p className="muted">Connecting…</p>}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
