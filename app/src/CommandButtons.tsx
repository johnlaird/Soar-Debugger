import { useState } from "react";

const KEY = "soar-debugger.commandButtons";

export interface CommandButton {
  label: string;
  command: string;
}

const DEFAULTS: CommandButton[] = [
  { label: "init-soar", command: "init-soar" },
  { label: "Goal stack", command: "print --stack" },
  { label: "Matches", command: "matches" },
  { label: "Stats", command: "stats" },
];

function load(): CommandButton[] {
  try {
    const raw = localStorage.getItem(KEY);
    return raw ? (JSON.parse(raw) as CommandButton[]) : DEFAULTS;
  } catch {
    return DEFAULTS;
  }
}

/**
 * A row of buttons below the prompt, each running Soar commands (one per
 * line), like the Java debugger's command buttons. The user adds, edits and
 * removes them; they are kept between sessions.
 */
export function CommandButtons({ onRun }: { onRun: (command: string) => void }) {
  const [buttons, setButtons] = useState<CommandButton[]>(load);
  const [editing, setEditing] = useState(false);
  const save = (next: CommandButton[]) => {
    setButtons(next);
    try {
      localStorage.setItem(KEY, JSON.stringify(next));
    } catch {
      // Then they last for this session only.
    }
  };
  const change = (i: number, patch: Partial<CommandButton>) =>
    save(buttons.map((b, j) => (j === i ? { ...b, ...patch } : b)));
  const run = (b: CommandButton) =>
    b.command
      .split("\n")
      .map((c) => c.trim())
      .filter(Boolean)
      .forEach(onRun);

  return (
    <div className={`command-buttons ${editing ? "editing" : ""}`} role="toolbar" aria-label="Command buttons">
      {editing
        ? buttons.map((b, i) => (
            <span key={i} className="command-edit">
              <input aria-label="Button label" value={b.label} onChange={(e) => change(i, { label: e.target.value })} />
              <textarea
                aria-label="Button command"
                rows={1}
                value={b.command}
                onChange={(e) => change(i, { command: e.target.value })}
              />
              <button
                type="button"
                aria-label={`Remove ${b.label}`}
                onClick={() => save(buttons.filter((_, j) => j !== i))}
              >
                ×
              </button>
            </span>
          ))
        : buttons.map((b, i) => (
            <button key={i} type="button" title={b.command} onClick={() => run(b)}>
              {b.label || b.command}
            </button>
          ))}
      {editing && (
        <button type="button" onClick={() => save([...buttons, { label: "", command: "" }])}>
          + Add button
        </button>
      )}
      <button
        type="button"
        className="command-buttons-edit"
        onClick={() => {
          if (editing) save(buttons.filter((b) => b.command.trim()));
          setEditing(!editing);
        }}
      >
        {editing ? "Done" : "Edit buttons"}
      </button>
    </div>
  );
}
