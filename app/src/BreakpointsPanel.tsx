import { useEffect, useRef, useState } from "react";
import type { CoreClient } from "./protocol";
import {
  BREAKPOINT_KINDS,
  describe,
  type Breakpoint,
  type BreakpointCondition,
  type Hit,
} from "./history";

const STORAGE_KEY = "soar-debugger.breakpoints";

function load(): Breakpoint[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    const list = raw ? (JSON.parse(raw) as Breakpoint[]) : [];
    // Ids belong to the core: a new session numbers them again.
    return list.map((b) => ({ ...b, id: undefined, hits: undefined }));
  } catch {
    return [];
  }
}

/**
 * Conditional breakpoints (design, "Decision timeline, breakpoints and
 * history"): the core tests them as the trace arrives and stops the run.
 * They are kept between sessions in the app's storage.
 */
export function BreakpointsPanel({
  client,
  version,
  lastHit,
  onShowDecision,
}: {
  client: CoreClient;
  /** Changes at every stop, to refresh hit counts. */
  version: number;
  lastHit: Hit | null;
  onShowDecision: (decision: number) => void;
}) {
  const [list, setList] = useState<Breakpoint[]>(load);
  const [adding, setAdding] = useState<BreakpointCondition["kind"] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const sent = useRef(false);

  const send = (next: Breakpoint[]) => {
    client
      .request<{ breakpoints: Breakpoint[] }>("soar/setBreakpoints", { breakpoints: next })
      .then((r) => {
        setList(r.breakpoints);
        setError(null);
        localStorage.setItem(STORAGE_KEY, JSON.stringify(r.breakpoints));
      })
      .catch((e: unknown) => setError(String(e)));
  };

  // Hand the saved breakpoints to the core once, then follow hit counts.
  useEffect(() => {
    if (!sent.current) {
      sent.current = true;
      send(list);
      return;
    }
    client
      .request<{ breakpoints: Breakpoint[] }>("soar/breakpoints")
      .then((r) => setList(r.breakpoints))
      .catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, version]);

  return (
    <section className="panel breakpoints" aria-label="Breakpoints">
      <div className="panel-head">
        <h2>Breakpoints</h2>
        {adding === null && (
          <button type="button" onClick={() => setAdding("operator")}>
            + Add
          </button>
        )}
      </div>
      {adding !== null && (
        <AddBreakpoint
          kind={adding}
          onKind={setAdding}
          onCancel={() => setAdding(null)}
          onAdd={(c) => {
            setAdding(null);
            send([...list, { ...c, enabled: true }]);
          }}
        />
      )}
      {list.length === 0 && adding === null && (
        <p className="muted">No breakpoints. Add one to stop on an operator, a rule, a WME, an impasse or output.</p>
      )}
      <ul className="bp-list">
        {list.map((b, i) => {
          const { title, detail } = describe(b);
          return (
            <li key={b.id ?? `new${i}`} className={b.enabled ? "on" : "off"}>
              <span className="bp-dot" aria-hidden="true" />
              <div className="bp-text">
                <div className="bp-title">
                  {title}
                  {b.hits ? <span className="muted"> · {b.hits} hit{b.hits > 1 ? "s" : ""}</span> : null}
                </div>
                <div className="bp-detail">{detail}</div>
              </div>
              <input
                type="checkbox"
                role="switch"
                aria-label={`Enable ${title}`}
                checked={b.enabled}
                onChange={(e) => send(list.map((o) => (o === b ? { ...o, enabled: e.target.checked } : o)))}
              />
              <button type="button" aria-label={`Remove ${title}`} onClick={() => send(list.filter((o) => o !== b))}>
                ×
              </button>
            </li>
          );
        })}
      </ul>
      {lastHit && (
        <div className="last-hit">
          <strong>Last hit</strong> at {lastHit.decision}: {lastHit.description}.{" "}
          <a href="#" onClick={(e) => (e.preventDefault(), onShowDecision(lastHit.decision))}>
            Show
          </a>
        </div>
      )}
      {error && <p className="error">{error}</p>}
      <p className="muted small">
        With Soar 9.6 the run stops a phase or two after the hit; the hit is marked at its decision.
      </p>
    </section>
  );
}

function AddBreakpoint({
  kind,
  onKind,
  onAdd,
  onCancel,
}: {
  kind: BreakpointCondition["kind"];
  onKind: (k: BreakpointCondition["kind"]) => void;
  onAdd: (c: BreakpointCondition) => void;
  onCancel: () => void;
}) {
  const [text, setText] = useState("");
  const [number, setNumber] = useState("");
  const [flag, setFlag] = useState(false);
  const n = Number.parseInt(number, 10);

  const condition = (): BreakpointCondition | null => {
    switch (kind) {
      case "decision":
        return Number.isFinite(n) ? { kind, decision: n } : null;
      case "operator":
        return { kind, name: text.trim() || "*", minDepth: Number.isFinite(n) ? n : 0 };
      case "rule":
        return text.trim() ? { kind, name: text.trim() } : null;
      case "wme":
        return text.trim() ? { kind, pattern: text.trim(), disappears: flag } : null;
      case "impasse":
        return { kind, impasse: text.trim(), minDepth: Number.isFinite(n) ? n : 0 };
      case "output":
      case "input":
        return { kind };
      case "repeat":
        return { kind, count: Number.isFinite(n) && n > 1 ? n : 10, name: text.trim() };
    }
  };

  const textLabel: Partial<Record<BreakpointCondition["kind"], string>> = {
    operator: "operator name (* matches anything)",
    rule: "rule name (* matches anything)",
    wme: "(<s> ^attribute <value>)",
    impasse: "kind, e.g. state no-change (empty: any)",
    repeat: "operator name (empty: any)",
  };
  const numberLabel: Partial<Record<BreakpointCondition["kind"], string>> = {
    decision: "decision",
    operator: "minimum depth",
    impasse: "minimum depth",
    repeat: "times in a row (10)",
  };

  return (
    <form
      className="bp-add"
      onSubmit={(e) => {
        e.preventDefault();
        const c = condition();
        if (c) onAdd(c);
      }}
    >
      <select aria-label="Breakpoint kind" value={kind} onChange={(e) => onKind(e.target.value as BreakpointCondition["kind"])}>
        {BREAKPOINT_KINDS.map((k) => (
          <option key={k.kind} value={k.kind}>
            {k.label}
          </option>
        ))}
      </select>
      {textLabel[kind] && (
        <input aria-label={textLabel[kind]} placeholder={textLabel[kind]} value={text} onChange={(e) => setText(e.target.value)} />
      )}
      {numberLabel[kind] && (
        <input
          aria-label={numberLabel[kind]}
          placeholder={numberLabel[kind]}
          inputMode="numeric"
          className="narrow"
          value={number}
          onChange={(e) => setNumber(e.target.value)}
        />
      )}
      {kind === "wme" && (
        <label className="check">
          <input type="checkbox" checked={flag} onChange={(e) => setFlag(e.target.checked)} /> disappears
        </label>
      )}
      <button type="submit" disabled={condition() === null}>
        Add
      </button>
      <button type="button" onClick={onCancel}>
        Cancel
      </button>
    </form>
  );
}
