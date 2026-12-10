import { useEffect, useMemo, useState, type FormEvent } from "react";
import { CoreClient, type DapEvent, type Transport } from "./protocol";

interface TraceLine {
  id: number;
  kind: "command" | "output" | "error" | "event";
  text: string;
}

// The main window's five regions, from docs/design (Figure 1). Only the
// toolbar, trace and interaction window do anything yet; the other regions
// are filled in by stages 2 to 4.
export function App({ transport }: { transport: Transport }) {
  const [lines, setLines] = useState<TraceLine[]>([]);
  const [status, setStatus] = useState("Connecting…");
  const [decision, setDecision] = useState(0);
  const [input, setInput] = useState("");

  const client = useMemo(() => {
    let nextId = 0;
    const add = (kind: TraceLine["kind"], text: string) =>
      setLines((ls) => [...ls, { id: nextId++, kind, text }]);
    const onEvent = (e: DapEvent) => {
      if (e.event === "stopped") {
        const soar = e.body?.soar as { decision?: number } | undefined;
        if (soar?.decision !== undefined) setDecision(soar.decision);
        add("event", `stopped at decision ${soar?.decision ?? "?"}`);
      }
    };
    return { core: new CoreClient(transport, onEvent), add };
  }, [transport]);

  useEffect(() => {
    let cancelled = false;
    client.core
      .request("initialize", { adapterID: "soar", clientID: "soar-debugger" })
      .then((r) => {
        if (cancelled) return;
        const soar = r.body?.soar as { coreVersion?: string; kernel?: string } | undefined;
        setStatus(`${soar?.kernel ?? "kernel"} · core ${soar?.coreVersion ?? "?"}`);
      })
      .catch((e: unknown) => !cancelled && setStatus(`Not connected: ${String(e)}`));
    return () => {
      cancelled = true;
    };
  }, [client]);

  const run = (command: string, args?: unknown) =>
    client.core.request(command, args).catch((e: unknown) => client.add("error", String(e)));

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const command = input.trim();
    if (!command) return;
    setInput("");
    client.add("command", command);
    try {
      const r = await client.core.request("evaluate", { expression: command, context: "repl" });
      client.add("output", String(r.body?.result ?? ""));
    } catch (err) {
      client.add("error", String(err));
    }
  };

  return (
    <div className="window">
      <header className="toolbar">
        <span className="agent-tab">soar1</span>
        <button onClick={() => run("next", { threadId: 1 })}>Step decision</button>
        <button onClick={() => run("continue", { threadId: 1 })}>Run</button>
        <button onClick={() => run("pause", { threadId: 1 })}>Stop</button>
        <span className="decision">Decision {decision}</span>
        <span className="status" role="status">
          {status}
        </span>
      </header>

      <aside className="left">
        <Placeholder title="Goal stack" stage={2} />
        <Placeholder title="Task panel" stage={2} />
      </aside>

      <main className="center">
        <section className="trace" aria-label="Trace">
          {lines.map((l) => (
            <div key={l.id} className={`line ${l.kind}`}>
              {l.kind === "command" ? `soar1> ${l.text}` : l.text}
            </div>
          ))}
        </section>
        <form className="prompt" onSubmit={submit}>
          <label htmlFor="command">soar1&gt;</label>
          <input
            id="command"
            value={input}
            onChange={(e) => setInput(e.target.value)}
            autoComplete="off"
            spellCheck={false}
          />
        </form>
      </main>

      <aside className="right">
        <Placeholder title="Inspector" stage={2} />
      </aside>

      <footer className="timeline">
        <Placeholder title="Decision timeline" stage={4} />
      </footer>
    </div>
  );
}

function Placeholder({ title, stage }: { title: string; stage: number }) {
  return (
    <section className="panel">
      <h2>{title}</h2>
      <p className="muted">Arrives in stage {stage}.</p>
    </section>
  );
}
