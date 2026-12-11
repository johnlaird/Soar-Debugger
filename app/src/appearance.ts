import { setRowHeight } from "./TraceView";

/** How the debugger looks: chosen from the Appearance menu, saved in the configuration file. */
export interface Appearance {
  background: string;
  font: string;
  traceFont: string;
  fontSize: number;
}

export interface Background {
  name: string;
  /** Behind the panels. */
  canvas: string;
  /** The toolbar's lower edge and the trace toolbar. */
  chrome: string;
  /** The prompt and the command buttons. */
  tint: string;
}

export const BACKGROUNDS: Background[] = [
  { name: "Slate", canvas: "#e6eaef", chrome: "#f3f5f7", tint: "#fafbfc" },
  { name: "Light rust", canvas: "#ebcdb9", chrome: "#f6e4d8", tint: "#fbf3ee" },
  { name: "Pale rust", canvas: "#f3e3d8", chrome: "#faf0e9", tint: "#fdf8f4" },
  { name: "Terracotta", canvas: "#e2b9a0", chrome: "#f2dccd", tint: "#f9efe8" },
  { name: "Sand", canvas: "#ece5d6", chrome: "#f6f1e6", tint: "#fbf9f3" },
  { name: "Sage", canvas: "#dfe8dc", chrome: "#eef3ec", tint: "#f7faf6" },
  { name: "Sky", canvas: "#dce8f3", chrome: "#edf3f9", tint: "#f6f9fc" },
  { name: "Lavender", canvas: "#e6e1f0", chrome: "#f2eff7", tint: "#f9f7fb" },
];

export const FONTS: { name: string; css: string }[] = [
  { name: "System", css: 'system-ui, -apple-system, "Segoe UI", sans-serif' },
  { name: "Segoe UI", css: '"Segoe UI", system-ui, sans-serif' },
  { name: "Arial", css: "Arial, Helvetica, sans-serif" },
  { name: "Verdana", css: "Verdana, Geneva, sans-serif" },
  { name: "Tahoma", css: "Tahoma, Verdana, sans-serif" },
  { name: "Georgia", css: "Georgia, serif" },
];

export const TRACE_FONTS: { name: string; css: string }[] = [
  { name: "System monospace", css: 'ui-monospace, "SF Mono", Menlo, Consolas, "DejaVu Sans Mono", monospace' },
  { name: "Consolas", css: "Consolas, monospace" },
  { name: "Cascadia Mono", css: '"Cascadia Mono", Consolas, monospace' },
  { name: "Courier New", css: '"Courier New", Courier, monospace' },
  { name: "Lucida Console", css: '"Lucida Console", Monaco, monospace' },
];

export const FONT_SIZES = [11, 12, 13, 14, 15, 16, 18, 20];

export const DEFAULT_APPEARANCE: Appearance = {
  background: "Slate",
  font: "System",
  traceFont: "System monospace",
  fontSize: 13,
};

const KEY = "soar-debugger.appearance";

function inApp(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function normalize(raw: unknown): Appearance {
  const a = { ...DEFAULT_APPEARANCE, ...(raw && typeof raw === "object" ? (raw as Partial<Appearance>) : {}) };
  if (!FONT_SIZES.includes(a.fontSize)) a.fontSize = DEFAULT_APPEARANCE.fontSize;
  return a;
}

/** Reads the configuration file (in the app) or local storage (elsewhere). */
export async function loadAppearance(): Promise<Appearance> {
  try {
    if (inApp()) {
      const { invoke } = await import("@tauri-apps/api/core");
      const text = await invoke<string | null>("read_settings");
      if (text) return normalize((JSON.parse(text) as { appearance?: unknown }).appearance);
    }
    const raw = localStorage.getItem(KEY);
    return normalize(raw ? JSON.parse(raw) : null);
  } catch {
    return DEFAULT_APPEARANCE;
  }
}

/** Writes the appearance to the configuration file (and local storage). */
export async function saveAppearance(a: Appearance): Promise<string | null> {
  try {
    localStorage.setItem(KEY, JSON.stringify(a));
  } catch {
    // The configuration file still has it in the app.
  }
  if (!inApp()) return null;
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const text = await invoke<string | null>("read_settings");
    const settings = text ? (JSON.parse(text) as Record<string, unknown>) : {};
    return await invoke<string>("write_settings", { text: JSON.stringify({ ...settings, appearance: a }, null, 2) });
  } catch {
    return null;
  }
}

/** Applies the appearance to the window. */
export function applyAppearance(a: Appearance) {
  const root = document.documentElement.style;
  const bg = BACKGROUNDS.find((b) => b.name === a.background) ?? BACKGROUNDS[0]!;
  root.setProperty("--canvas", bg.canvas);
  root.setProperty("--chrome", bg.chrome);
  root.setProperty("--tint", bg.tint);
  root.setProperty("--ui-font", (FONTS.find((f) => f.name === a.font) ?? FONTS[0]!).css);
  root.setProperty("--mono", (TRACE_FONTS.find((f) => f.name === a.traceFont) ?? TRACE_FONTS[0]!).css);
  root.fontSize = `${a.fontSize}px`;
  const row = Math.round((a.fontSize * 18) / 13);
  root.setProperty("--row", `${row}px`);
  setRowHeight(row);
}
