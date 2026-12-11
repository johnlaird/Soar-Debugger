import { open } from "@tauri-apps/plugin-dialog";

const LAST_DIR_KEY = "soar-debugger.lastDir";

const SOAR_FILES = [
  { name: "Soar files", extensions: ["soar"] },
  { name: "All files", extensions: ["*"] },
];

function lastDir(): string | undefined {
  try {
    return localStorage.getItem(LAST_DIR_KEY) ?? undefined;
  } catch {
    return undefined;
  }
}

function remember(path: string) {
  const dir = path.replace(/[\\/][^\\/]*$/, "");
  try {
    if (dir) localStorage.setItem(LAST_DIR_KEY, dir);
  } catch {
    // Then the dialog starts in its own default folder next time.
  }
}

/**
 * Asks the user to pick a file (or a folder) with the system's dialog.
 * Returns null when they cancel, or when there is no dialog (the UI running
 * outside the desktop app).
 */
export async function pickPath(what: "soar-file" | "json" | "program" | "folder", title: string): Promise<string | null> {
  try {
    const picked = await open({
      title,
      directory: what === "folder",
      multiple: false,
      defaultPath: what === "soar-file" ? lastDir() : undefined,
      filters:
        what === "soar-file" ? SOAR_FILES : what === "json" ? [{ name: "JSON files", extensions: ["json"] }] : undefined,
    });
    const path = typeof picked === "string" ? picked : null;
    if (path && what === "soar-file") remember(path);
    return path;
  } catch {
    return null;
  }
}

/** A path as Soar should see it: forward slashes, which Windows accepts. */
export function soarPath(path: string): string {
  return path.trim().replace(/\\/g, "/");
}

/**
 * The Soar command that loads a file: forward slashes (which Windows also
 * accepts, and which Soar does not read as escapes), and braces around a
 * path with spaces.
 */
export function sourceCommand(path: string): string {
  const p = soarPath(path);
  return `source ${/\s/.test(p) ? `{${p}}` : p}`;
}
