import { open, save } from "@tauri-apps/plugin-dialog";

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
export async function pickPath(
  what: "soar-file" | "json" | "checkpoint" | "program" | "folder" | "vsa",
  title: string,
): Promise<string | null> {
  try {
    const picked = await open({
      title,
      directory: what === "folder",
      multiple: false,
      defaultPath: what === "soar-file" || what === "vsa" ? lastDir() : undefined,
      filters:
        what === "soar-file"
          ? SOAR_FILES
          : what === "checkpoint"
            ? CHECKPOINT_FILES
            : what === "json"
              ? [{ name: "JSON files", extensions: ["json"] }]
              : what === "vsa"
                ? [
                    { name: "Visual Soar projects", extensions: ["json", "vsa"] },
                    { name: "All files", extensions: ["*"] },
                  ]
                : undefined,
    });
    const path = typeof picked === "string" ? picked : null;
    if (path && what === "soar-file") remember(path);
    return path;
  } catch {
    return null;
  }
}

const CHECKPOINT_FILES = [
  { name: "Soar debugger checkpoints", extensions: ["json"] },
  { name: "All files", extensions: ["*"] },
];

/**
 * Asks the user where to save a checkpoint, starting with `name` in the
 * folder agents were last picked from. Null when they cancel or there is no
 * dialog.
 */
export async function pickCheckpointSavePath(name: string): Promise<string | null> {
  try {
    const dir = lastDir();
    const picked = await save({
      title: "Save a checkpoint",
      defaultPath: dir ? `${dir}/${name}` : name,
      filters: CHECKPOINT_FILES,
    });
    return typeof picked === "string" ? picked : null;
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
