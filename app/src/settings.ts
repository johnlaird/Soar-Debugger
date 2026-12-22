import { EXTRA_DEFAULT, FOLD_DEFAULT, FOLD_OPTIONS, type FoldFlags, KIND_GROUPS, WATCHED } from "./TraceView";

/** The choices made in the Settings layout, besides the appearance. */
export interface Settings {
  /** The watch level new agents start at, unless their files set another. */
  startupWatch: number;
  /** The trace groups shown that watch does not govern. */
  alsoShow: string[];
  /** What the trace folds. */
  fold: FoldFlags;
  /** How deep the inspector prints a selected identifier, as in `print --depth`. */
  printDepth: number;
}

export const PRINT_DEPTHS = [1, 2, 3, 4, 5, 6];

/** Soar's own watch level for a new agent. */
export const SOAR_WATCH = 1;

export const DEFAULT_SETTINGS: Settings = {
  startupWatch: SOAR_WATCH,
  alsoShow: EXTRA_DEFAULT,
  fold: FOLD_DEFAULT,
  printDepth: 2,
};

const KEY = "soar-debugger.settings";

export function inApp(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

type Stored = Record<string, unknown>;

/** The configuration file's contents (in the app) or local storage's (elsewhere). */
export async function readStored(): Promise<Stored> {
  let text: string | null;
  if (inApp()) {
    const { invoke } = await import("@tauri-apps/api/core");
    text = await invoke<string | null>("read_settings");
  } else {
    text = localStorage.getItem(KEY);
  }
  return text ? (JSON.parse(text) as Stored) : {};
}

// Each write reads the file first, so writes go one at a time.
let writes: Promise<unknown> = Promise.resolve();

/**
 * Changes these entries and keeps the others. Gives the configuration
 * file's path, or null outside the app or when it could not be written.
 */
export function writeStored(patch: Stored): Promise<string | null> {
  const write = async () => {
    try {
      const text = JSON.stringify({ ...(await readStored()), ...patch }, null, 2);
      if (inApp()) {
        const { invoke } = await import("@tauri-apps/api/core");
        return await invoke<string>("write_settings", { text });
      }
      localStorage.setItem(KEY, text);
    } catch {
      // Unreadable (perhaps edited by hand): leave it as it is.
    }
    return null;
  };
  const done = writes.then(write);
  writes = done;
  return done;
}

/** Settings from what was stored; anything missing or invalid gets its default. */
export function normalizeSettings(raw: Stored): Settings {
  const level = raw.startupWatch;
  const depth = raw.printDepth;
  const extras = KIND_GROUPS.map((g) => g.key).filter((k) => !WATCHED[k]);
  const fold = { ...FOLD_DEFAULT };
  if (raw.fold && typeof raw.fold === "object") {
    for (const { key } of FOLD_OPTIONS) {
      const on = (raw.fold as Stored)[key];
      if (typeof on === "boolean") fold[key] = on;
    }
  }
  return {
    startupWatch:
      typeof level === "number" && Number.isInteger(level) && level >= 0 && level <= 5
        ? level
        : DEFAULT_SETTINGS.startupWatch,
    alsoShow: Array.isArray(raw.alsoShow)
      ? extras.filter((k) => (raw.alsoShow as unknown[]).includes(k))
      : DEFAULT_SETTINGS.alsoShow,
    fold,
    printDepth: PRINT_DEPTHS.includes(depth as number) ? (depth as number) : DEFAULT_SETTINGS.printDepth,
  };
}

export async function loadSettings(): Promise<Settings> {
  try {
    return normalizeSettings(await readStored());
  } catch {
    return DEFAULT_SETTINGS;
  }
}
