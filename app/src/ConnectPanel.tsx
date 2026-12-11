import { useState, type FormEvent } from "react";
import { pickPath, soarPath } from "./files";

const SETTINGS_KEY = "soar-debugger.connect";

export interface ConnectSettings {
  host: string;
  port: string;
  soarPath: string;
  source: string;
}

function load(): ConnectSettings {
  const defaults = { host: "127.0.0.1", port: "12121", soarPath: "soar", source: "" };
  try {
    const raw = localStorage.getItem(SETTINGS_KEY);
    return raw ? { ...defaults, ...(JSON.parse(raw) as Partial<ConnectSettings>) } : defaults;
  } catch {
    return defaults;
  }
}

export type ConnectRequest =
  | { command: "attach"; args: { host: string; port: number } | { kernel: "fake" } }
  | { command: "launch"; args: { soarPath: string; source?: string } }
  | { command: "launch"; args: { kernel: "soar-lite"; source?: string } };

interface Props {
  busy: boolean;
  error: string | null;
  onConnect: (request: ConnectRequest) => void;
}

/**
 * Shown until the debugger is attached: attach to a kernel that listens for
 * SML connections (an environment, or the Java debugger's kernel), run
 * Soar-Lite inside the debugger (which can step back), start CSoar (Soar
 * 9.6's `soar` program), or try the debugger on a fake kernel. Soar-Rust has
 * a place here but cannot be started yet.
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
  const browse = async (what: "soar-file" | "program" | "folder", title: string) => {
    const path = await pickPath(what, title);
    if (path) update(what === "soar-file" ? { source: path } : { soarPath: path });
  };

  const embed = (e: FormEvent) => {
    e.preventDefault();
    const source = soarPath(s.source);
    onConnect({ command: "launch", args: { kernel: "soar-lite", ...(source ? { source } : {}) } });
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
      <form onSubmit={attach} className="card">
        <h2>Attach to a running kernel</h2>
        <p className="muted">A Soar 9.6 kernel or Soar-Lite listening for SML connections.</p>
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
      </form>
      <div className="card">
        <h2>Agent to load</h2>
        <p className="muted">Sourced into the kernel you start below. You can also load files later with Source….</p>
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
      <form onSubmit={embed} className="card">
        <h2>Start Soar-Lite</h2>
        <p className="muted">
          Soar-Lite runs in the debugger itself and keeps snapshots, so you can step back to an earlier decision and
          continue from there.
        </p>
        <button type="submit" disabled={busy}>
          Start Soar-Lite
        </button>
      </form>
      <form onSubmit={launch} className="card">
        <h2>Start CSoar</h2>
        <p className="muted">
          Runs regular Soar 9.6 (its <code>soar</code> command-line program) with a listener and attaches to it. Pick
          the program, or the Soar install folder; the debugger remembers it.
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
      <div className="card">
        <h2>Start Soar-Rust</h2>
        <p className="muted">Soar-Rust is not available yet. This button will start it once it is.</p>
        <button type="button" disabled title="Soar-Rust is not available yet">
          Start Soar-Rust
        </button>
      </div>
      <div className="card">
        <h2>Try it</h2>
        <p className="muted">A fake kernel with one agent, for trying the debugger without Soar.</p>
        <button
          type="button"
          disabled={busy}
          onClick={() => onConnect({ command: "attach", args: { kernel: "fake" } })}
        >
          Use the demo kernel
        </button>
      </div>
      {busy && <p className="muted">Connecting…</p>}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
