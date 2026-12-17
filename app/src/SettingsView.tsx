import { type ReactNode, useEffect, useState } from "react";
import type { CoreClient, TraceWindow, WatchSettings } from "./protocol";
import {
  FOLD_OPTIONS,
  type FoldFlags,
  KIND_GROUPS,
  WATCHED,
  WATCH_LEVELS,
  watchCommand,
  watchLevel,
} from "./TraceView";

interface Props {
  /** The Appearance section (background, fonts, size). */
  appearance: ReactNode;
  client: CoreClient;
  threadId: number;
  /** Changes whenever the trace may have changed (a watch command adds a line). */
  version: number;
  /** Runs a command in the agent, as if typed at the prompt. */
  onCommand: (command: string) => void;
  /** The groups not set by watch that the trace shows. */
  extras: Set<string>;
  onExtras: (extras: Set<string>) => void;
  /** What the trace folds. */
  fold: FoldFlags;
  onFold: (fold: FoldFlags) => void;
}

/**
 * The Settings layout: what the trace shows (the agent's watch settings,
 * changed through the watch command, plus the debugger's own filters) and
 * what it folds, and the window's appearance. Kept out of the Run layout so
 * the trace has the room.
 */
export function SettingsView({
  appearance,
  client,
  threadId,
  version,
  onCommand,
  extras,
  onExtras,
  fold,
  onFold,
}: Props) {
  const [watch, setWatch] = useState<WatchSettings | null>(null);
  useEffect(() => {
    let live = true;
    client
      .request<TraceWindow>("soar/trace", { threadId, count: 0 })
      .then((w) => live && setWatch(w.userTrace ?? null))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [client, threadId, version]);

  const level = watch ? watchLevel(watch) : null;
  return (
    <div className="settings-view">
      <section className="panel" aria-label="Watch">
        <h2>Watch</h2>
        <p className="hint">
          What Soar traces, set by the <code>watch</code> command. Changing it here runs the command, so typing{" "}
          <code>watch 3</code> at the prompt does the same.
        </p>
        <label className="level">
          Level{" "}
          <select
            aria-label="Watch level"
            value={watch ? String(level ?? "") : ""}
            onChange={(e) => e.target.value !== "" && onCommand(`watch ${e.target.value}`)}
          >
            <option value="" disabled>
              {watch ? "custom" : "?"}
            </option>
            {WATCH_LEVELS.map((label, n) => (
              <option key={n} value={n}>
                {n} {label}
              </option>
            ))}
          </select>
        </label>
        {KIND_GROUPS.filter((g) => WATCHED[g.key]).map((g) => {
          const on = !!watch && WATCHED[g.key]!.on(watch);
          return (
            <label key={g.key} className="opt">
              <input
                type="checkbox"
                checked={on}
                disabled={!watch}
                onChange={() => onCommand(watchCommand(g.key, !on))}
              />
              {g.label}
            </label>
          );
        })}
      </section>
      <section className="panel" aria-label="Also show">
        <h2>Also show</h2>
        <p className="hint">Trace lines that watch does not govern.</p>
        {KIND_GROUPS.filter((g) => !WATCHED[g.key]).map((g) => (
          <label key={g.key} className="opt">
            <input
              type="checkbox"
              checked={extras.has(g.key)}
              onChange={() => {
                const n = new Set(extras);
                if (n.has(g.key)) n.delete(g.key);
                else n.add(g.key);
                onExtras(n);
              }}
            />
            {g.label}
          </label>
        ))}
      </section>
      <section className="panel" aria-label="Fold">
        <h2>Fold</h2>
        <p className="hint">Fold the trace by these; any line can still be folded by hand.</p>
        {FOLD_OPTIONS.map((o) => (
          <label key={o.key} className="opt">
            <input type="checkbox" checked={fold[o.key]} onChange={() => onFold({ ...fold, [o.key]: !fold[o.key] })} />
            {o.label}
          </label>
        ))}
      </section>
      {appearance}
    </div>
  );
}
