import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import type { CompletionTarget } from "./protocol";
import { commonPrefix, highlight, matchBracket, openBrackets } from "./soarText";

const HISTORY_KEY = "soar-debugger.history";
const HISTORY_MAX = 1000;

export function loadHistory(): string[] {
  try {
    const raw = localStorage.getItem(HISTORY_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

function saveHistory(history: string[]) {
  try {
    localStorage.setItem(HISTORY_KEY, JSON.stringify(history.slice(-HISTORY_MAX)));
  } catch {
    // Storage may be unavailable; history then lasts for this session only.
  }
}

interface Props {
  agent: string;
  /** Commands typed now wait for the next stop. */
  running: boolean;
  /** The kernel is gone: nothing can be entered. */
  lost?: boolean;
  queued: number;
  onSubmit: (command: string) => void;
  complete: (text: string, column: number) => Promise<CompletionTarget[]>;
}

/**
 * The interaction window's prompt: multi-line entry for `sp` (Enter sends
 * only once the brackets balance), highlighting with bracket matching,
 * history kept across sessions (Up/Down, Ctrl+R to search) and Tab
 * completion of commands, rule names and identifiers.
 */
export function Prompt({ agent, running, lost = false, queued, onSubmit, complete }: Props) {
  const [text, setText] = useState("");
  const [caret, setCaret] = useState(0);
  const [history, setHistory] = useState<string[]>(loadHistory);
  const historyPos = useRef<number | null>(null);
  const draft = useRef("");
  const [choices, setChoices] = useState<{ items: CompletionTarget[]; selected: number } | null>(null);
  const [searching, setSearching] = useState<string | null>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  const overlay = useRef<HTMLPreElement>(null);

  useEffect(() => {
    const el = area.current;
    if (el && el.selectionStart !== caret) el.setSelectionRange(caret, caret);
  }, [caret, text]);

  const set = (value: string, at = value.length) => {
    setText(value);
    setCaret(at);
  };

  const submit = () => {
    const command = text.trim();
    if (!command) return;
    const next = [...history.filter((h) => h !== command), command];
    setHistory(next);
    saveHistory(next);
    historyPos.current = null;
    setChoices(null);
    set("");
    onSubmit(command);
  };

  const recall = (delta: number) => {
    if (history.length === 0) return;
    if (historyPos.current === null) {
      draft.current = text;
      historyPos.current = history.length;
    }
    const pos = Math.min(history.length, Math.max(0, historyPos.current + delta));
    historyPos.current = pos;
    set(pos === history.length ? draft.current : (history[pos] ?? ""));
  };

  const applyCompletion = (t: CompletionTarget, value = t.label) => {
    const start = t.start ?? caret;
    const length = t.length ?? 0;
    const next = text.slice(0, start) + value + text.slice(start + length);
    set(next, start + value.length);
    setChoices(null);
  };

  const tab = async () => {
    const items = await complete(text, caret + 1).catch(() => []);
    const [first] = items;
    if (!first) return;
    if (items.length === 1) {
      applyCompletion(first, `${first.label} `);
      return;
    }
    const prefix = commonPrefix(items.map((i) => i.label));
    const typed = first.length ?? 0;
    if (prefix.length > typed) applyCompletion(first, prefix);
    setChoices({
      items: items.map((i) => ({ ...i, length: Math.max(prefix.length, i.length ?? 0) })),
      selected: 0,
    });
  };

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (choices) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const n = choices.items.length;
        const step = e.key === "ArrowDown" ? 1 : n - 1;
        setChoices({ ...choices, selected: (choices.selected + step) % n });
        return;
      }
      const chosen = choices.items[choices.selected];
      if ((e.key === "Enter" || e.key === "Tab") && chosen) {
        e.preventDefault();
        applyCompletion(chosen);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setChoices(null);
        return;
      }
      setChoices(null);
    }
    if (e.key === "Tab") {
      e.preventDefault();
      void tab();
    } else if (e.key === "Enter" && !e.shiftKey) {
      // An unfinished `sp {...` continues on the next line.
      if (openBrackets(text) > 0) return;
      e.preventDefault();
      submit();
    } else if (e.key === "ArrowUp" && !text.slice(0, caret).includes("\n")) {
      e.preventDefault();
      recall(-1);
    } else if (e.key === "ArrowDown" && !text.slice(caret).includes("\n")) {
      e.preventDefault();
      recall(1);
    } else if (e.key === "r" && e.ctrlKey) {
      e.preventDefault();
      setSearching("");
    }
  };

  const matches =
    searching === null
      ? []
      : history.filter((h) => h.toLowerCase().includes(searching.toLowerCase())).reverse().slice(0, 12);

  const pair = matchBracket(text, caret);
  const spans = highlight(text, pair);

  return (
    <div className="prompt">
      {searching !== null && (
        <div className="popup history-search" role="listbox" aria-label="History search">
          <input
            autoFocus
            aria-label="Search history"
            placeholder="Search history"
            value={searching}
            onChange={(e) => setSearching(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                setSearching(null);
                area.current?.focus();
              } else if (e.key === "Enter") {
                e.preventDefault();
                if (matches[0] !== undefined) set(matches[0]);
                setSearching(null);
                area.current?.focus();
              }
            }}
          />
          {matches.map((m) => (
            <div
              key={m}
              role="option"
              aria-selected={false}
              className="choice"
              onMouseDown={(e) => {
                e.preventDefault();
                set(m);
                setSearching(null);
                area.current?.focus();
              }}
            >
              {m}
            </div>
          ))}
        </div>
      )}
      {choices && (
        <div className="popup completions" role="listbox" aria-label="Completions">
          {choices.items.slice(0, 50).map((c, i) => (
            <div
              key={c.label}
              role="option"
              aria-selected={i === choices.selected}
              className={`choice ${i === choices.selected ? "selected" : ""} t-${c.type ?? ""}`}
              onMouseDown={(e) => {
                e.preventDefault();
                applyCompletion(c);
              }}
            >
              {c.label}
            </div>
          ))}
        </div>
      )}
      <label htmlFor="command" className="prompt-label">
        {agent}&gt;
      </label>
      <div className="editor">
        <pre className="highlight" ref={overlay} aria-hidden="true">
          {spans.map((s, i) => (
            <span key={i} className={s.cls}>
              {s.text}
            </span>
          ))}
          {"\n"}
        </pre>
        <textarea
          id="command"
          ref={area}
          rows={Math.min(12, text.split("\n").length)}
          value={text}
          spellCheck={false}
          autoComplete="off"
          disabled={lost}
          placeholder={lost ? "The kernel disconnected" : running ? "Running: commands wait for the next stop" : ""}
          onChange={(e) => {
            historyPos.current = null;
            set(e.target.value, e.target.selectionStart);
          }}
          onSelect={(e) => setCaret(e.currentTarget.selectionStart)}
          onKeyDown={onKeyDown}
          onScroll={(e) => {
            if (overlay.current) overlay.current.scrollTop = e.currentTarget.scrollTop;
          }}
        />
      </div>
      {queued > 0 && <span className="queued">{queued} queued</span>}
    </div>
  );
}
