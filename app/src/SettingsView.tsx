import { type ReactNode, useEffect, useState } from "react";
import type { CoreClient, TraceWindow, WatchSettings } from "./protocol";
import { PRINT_DEPTHS, type Settings } from "./settings";
import { FOLD_OPTIONS, KIND_GROUPS, WATCHED, WATCH_LEVELS, watchCommand, watchLevel } from "./TraceView";

interface Props {
  /** The Appearance section (background, fonts, size). */
  appearance: ReactNode;
  client: CoreClient;
  threadId: number;
  /** Changes whenever the trace may have changed (a watch command adds a line). */
  version: number;
  /** Runs a command in the agent, as if typed at the prompt. */
  onCommand: (command: string) => void;
  /** The saved choices, and a function that changes and saves some of them. */
  settings: Settings;
  onSettings: (patch: Partial<Settings>) => void;
}

/**
 * The Settings layout: what the trace shows (the agent's watch settings,
 * changed through the watch command, plus the debugger's own filters) and
 * what it folds, how deep the inspector prints, and the window's appearance.
 * Kept out of the Run layout so the trace has the room. All but the agent's
 * own watch settings are saved in the configuration file.
 */
export function SettingsView({ appearance, client, threadId, version, onCommand, settings, onSettings }: Props) {
  const { alsoShow, fold, printDepth, startupWatch } = settings;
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
        <label className="level startup-watch">
          New agents start at{" "}
          <select value={startupWatch} onChange={(e) => onSettings({ startupWatch: Number(e.target.value) })}>
            {WATCH_LEVELS.map((label, n) => (
              <option key={n} value={n}>
                {n} {label}
              </option>
            ))}
          </select>
        </label>
        <p className="hint">Saved for later sessions. An agent whose files set another watch level keeps it.</p>
      </section>
      <section className="panel" aria-label="Also show">
        <h2>Also show</h2>
        <p className="hint">Trace lines that watch does not govern.</p>
        {KIND_GROUPS.filter((g) => !WATCHED[g.key]).map((g) => (
          <label key={g.key} className="opt">
            <input
              type="checkbox"
              checked={alsoShow.includes(g.key)}
              onChange={() =>
                onSettings({
                  alsoShow: alsoShow.includes(g.key) ? alsoShow.filter((k) => k !== g.key) : [...alsoShow, g.key],
                })
              }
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
            <input
              type="checkbox"
              checked={fold[o.key]}
              onChange={() => onSettings({ fold: { ...fold, [o.key]: !fold[o.key] } })}
            />
            {o.label}
          </label>
        ))}
      </section>
      <section className="panel" aria-label="Working memory">
        <h2>Working memory</h2>
        <p className="hint">
          How many levels the inspector opens when you click an identifier, as in <code>print --depth</code>. Any level
          can still be opened or closed by hand.
        </p>
        <label className="level">
          Print depth{" "}
          <select value={printDepth} onChange={(e) => onSettings({ printDepth: Number(e.target.value) })}>
            {PRINT_DEPTHS.map((n) => (
              <option key={n}>{n}</option>
            ))}
          </select>
        </label>
      </section>
      <Programs />
      {appearance}
    </div>
  );
}

const VISUAL_SOAR_KEY = "soar-debugger.visualSoar";
const CONNECT_KEY = "soar-debugger.connect";

function connectSettings(): Record<string, unknown> {
  try {
    return JSON.parse(localStorage.getItem(CONNECT_KEY) ?? "{}") as Record<string, unknown>;
  } catch {
    return {};
  }
}

/** The programs the debugger starts: kept on this computer, like the start page's fields. */
function Programs() {
  const [visualSoar, setVisualSoar] = useState(() => localStorage.getItem(VISUAL_SOAR_KEY) ?? "");
  const [soar, setSoar] = useState(() => {
    const path = connectSettings().soarPath;
    return typeof path === "string" ? path : "soar";
  });
  const save = (key: string, value: string) => {
    try {
      localStorage.setItem(key, value);
    } catch {
      // Then the choice lasts for this session only.
    }
  };
  return (
    <section className="panel" aria-label="Programs">
      <h2>Programs</h2>
      <label className="program">
        Visual Soar
        <input
          aria-label="Visual Soar program"
          placeholder="/path/to/VisualSoar.sh"
          value={visualSoar}
          onChange={(e) => {
            setVisualSoar(e.target.value);
            save(VISUAL_SOAR_KEY, e.target.value);
          }}
        />
      </label>
      <p className="hint">
        Started on the rule's project by the Visual Soar button in the Rules layout: its launcher (VisualSoar.bat or
        VisualSoar.sh), its .jar, or a command with {"{project}"}, {"{file}"} and {"{line}"}. Empty: the file opens in
        the system editor. To send rules from Visual Soar to the agent, choose Connect in its Soar Runtime menu.
      </p>
      <label className="program">
        Soar (CSoar)
        <input
          aria-label="Soar program or install folder"
          placeholder="soar"
          value={soar}
          onChange={(e) => {
            setSoar(e.target.value);
            save(CONNECT_KEY, JSON.stringify({ ...connectSettings(), soarPath: e.target.value }));
          }}
        />
      </label>
      <p className="hint">
        The <code>soar</code> program, or the Soar install folder, that Start CSoar on the start page runs. It is used
        the next time a kernel is started.
      </p>
    </section>
  );
}
