import { useCallback, useEffect, useRef, useState } from "react";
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

export interface BreakpointStore {
  list: Breakpoint[];
  error: string | null;
  /** Replaces the whole list in the core, and saves it. Resolves to whether the core took it. */
  send: (next: Breakpoint[]) => Promise<boolean>;
}

/**
 * The session's breakpoints: handed to the core when a kernel is attached
 * (`active`), followed for hit counts at every stop (`version`), and kept
 * between sessions in the app's storage. The Breakpoints panel lists them;
 * the Rules layout's "Stop on fire" adds and removes rule breakpoints.
 */
export function useBreakpoints(client: CoreClient, active: boolean, version: number): BreakpointStore {
  const [list, setList] = useState<Breakpoint[]>(load);
  const [error, setError] = useState<string | null>(null);
  const sent = useRef(false);
  const latest = useRef(list);
  useEffect(() => {
    latest.current = list;
  }, [list]);

  const send = useCallback(
    (next: Breakpoint[]) =>
      client
        .request<{ breakpoints: Breakpoint[] }>("soar/setBreakpoints", { breakpoints: next })
        .then((r) => {
          setList(r.breakpoints);
          setError(null);
          localStorage.setItem(STORAGE_KEY, JSON.stringify(r.breakpoints));
          return true;
        })
        .catch((e: unknown) => {
          setError(String(e).replace(/^Error: /, ""));
          return false;
        }),
    [client],
  );

  // Hand the saved breakpoints to the core once per connection, then
  // follow hit counts.
  useEffect(() => {
    if (!active) {
      sent.current = false;
      return;
    }
    if (!sent.current) {
      sent.current = true;
      void send(latest.current.map((b) => ({ ...b, id: undefined, hits: undefined })));
      return;
    }
    client
      .request<{ breakpoints: Breakpoint[] }>("soar/breakpoints")
      .then((r) => setList(r.breakpoints))
      .catch(() => {});
  }, [client, active, version, send]);

  return { list, error, send };
}

/**
 * Conditional breakpoints (design, "Decision timeline, breakpoints and
 * history"): the core tests them as the trace arrives and stops the run.
 */
export function BreakpointsPanel({
  store,
  lastHit,
  onShowDecision,
  delayedStop,
}: {
  store: BreakpointStore;
  /** The kernel stops a phase or two after a hit (Soar 9.6 over SML). */
  delayedStop?: boolean;
  lastHit: Hit | null;
  onShowDecision: (decision: number) => void;
}) {
  const { list, error: sendError, send } = store;
  const [adding, setAdding] = useState<BreakpointCondition["kind"] | null>(null);
  // The breakpoint being changed (its place in the list), in the same form.
  const [changing, setChanging] = useState<number | null>(null);
  const error = sendError;
  const close = () => (setAdding(null), setChanging(null));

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
          key={changing ?? "new"}
          kind={adding}
          initial={changing !== null ? list[changing] : undefined}
          onKind={setAdding}
          onCancel={close}
          onAdd={(c) => {
            // The form stays, with what was typed, until the core accepts it.
            const next =
              changing !== null
                ? list.map((o, i) => (i === changing ? { ...c, enabled: o.enabled } : o))
                : [...list, { ...c, enabled: true }];
            void send(next).then((ok) => ok && close());
          }}
        />
      )}
      {adding !== null && error && <p className="error">{error}</p>}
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
                onChange={(e) => void send(list.map((o) => (o === b ? { ...o, enabled: e.target.checked } : o)))}
              />
              <button
                type="button"
                className="bp-edit"
                aria-label={`Change ${title}`}
                title="Change this breakpoint"
                onClick={() => (setChanging(i), setAdding(b.kind))}
              >
                ✎
              </button>
              <button
                type="button"
                aria-label={`Remove ${title}`}
                title="Remove this breakpoint"
                onClick={() => (close(), void send(list.filter((o) => o !== b)))}
              >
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
      {adding === null && error && <p className="error">{error}</p>}
      {delayedStop && list.length > 0 && (
        <p className="muted small">
          With Soar 9.6 the run stops a phase or two after the hit; the hit is marked at its decision.
        </p>
      )}
    </section>
  );
}

function AddBreakpoint({
  kind,
  initial,
  onKind,
  onAdd,
  onCancel,
}: {
  kind: BreakpointCondition["kind"];
  /** A breakpoint to change; none adds a new one. */
  initial?: BreakpointCondition;
  onKind: (k: BreakpointCondition["kind"]) => void;
  onAdd: (c: BreakpointCondition) => void;
  onCancel: () => void;
}) {
  const start = initial as { name?: string; pattern?: string; impasse?: string } | undefined;
  const startNumber = initial as { decision?: number; minDepth?: number; count?: number } | undefined;
  const [text, setText] = useState(start?.name ?? start?.pattern ?? start?.impasse ?? "");
  const [number, setNumber] = useState(
    String(startNumber?.decision ?? startNumber?.minDepth ?? startNumber?.count ?? ""),
  );
  const [flag, setFlag] = useState(initial?.kind === "wme" && initial.disappears === true);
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
        <input
          aria-label={textLabel[kind]}
          placeholder={textLabel[kind]}
          value={text}
          autoFocus
          onChange={(e) => setText(e.target.value)}
        />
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
        {initial ? "Change" : "Add"}
      </button>
      <button type="button" onClick={onCancel}>
        Cancel
      </button>
    </form>
  );
}
