import { useState, type FormEvent } from "react";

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
 * SML connections (an environment, or the Java debugger's kernel), start a
 * kernel with Soar's `soar` program, run Soar-Lite inside the debugger (which
 * can step back), or try the debugger on a fake kernel.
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
  const embed = (e: FormEvent) => {
    e.preventDefault();
    const source = s.source.trim();
    onConnect({ command: "launch", args: { kernel: "soar-lite", ...(source ? { source } : {}) } });
  };
  const launch = (e: FormEvent) => {
    e.preventDefault();
    const source = s.source.trim();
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
      <form onSubmit={launch} className="card">
        <h2>Start a kernel</h2>
        <p className="muted">Runs Soar&apos;s command-line program with a listener and attaches to it.</p>
        <label>
          Soar program
          <input value={s.soarPath} onChange={(e) => update({ soarPath: e.target.value })} />
        </label>
        <label>
          Source file (optional)
          <input
            value={s.source}
            placeholder="/path/to/agent.soar"
            onChange={(e) => update({ source: e.target.value })}
          />
        </label>
        <button type="submit" disabled={busy}>
          Start
        </button>
      </form>
      <form onSubmit={embed} className="card">
        <h2>Run Soar-Lite inside the debugger</h2>
        <p className="muted">
          Soar-Lite runs in the debugger itself and keeps snapshots, so you can step back to an earlier decision and
          continue from there.
        </p>
        <label>
          Source file (optional)
          <input
            value={s.source}
            placeholder="/path/to/agent.soar"
            onChange={(e) => update({ source: e.target.value })}
          />
        </label>
        <button type="submit" disabled={busy}>
          Start Soar-Lite
        </button>
      </form>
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
