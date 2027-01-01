import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type {
  CoreClient,
  FoldSpec,
  SearchBy,
  SearchResult,
  TraceKind,
  TraceRow,
  TraceWindow,
  ViewSpec,
  WatchSettings,
} from "./protocol";
import { copyText } from "./clipboard";
import { tokenize } from "./soarText";

/** The height of one trace line, which follows the chosen font size. */
export let ROW_HEIGHT = 18;
export function setRowHeight(h: number) {
  ROW_HEIGHT = h;
}
const OVERSCAN = 60;
/** Lines are indented by goal depth up to this many levels; deeper ones show a number. */
export const MAX_INDENT = 8;
const INDENT = 14;

/** Kind filters, as the watch pane groups them. */
export const KIND_GROUPS: { key: string; label: string; kinds: TraceKind[] }[] = [
  { key: "decisions", label: "Decisions", kinds: ["decision", "state"] },
  { key: "phases", label: "Phases", kinds: ["phase", "subphase"] },
  { key: "firings", label: "Firings", kinds: ["firing", "retraction"] },
  { key: "wm", label: "WM changes", kinds: ["wmeAdd", "wmeRemove"] },
  { key: "prefs", label: "Preferences", kinds: ["preference"] },
  { key: "print", label: "Print", kinds: ["print"] },
  { key: "messages", label: "Messages", kinds: ["message", "warning", "error", "learning"] },
  { key: "commands", label: "Commands", kinds: ["command", "output", "error"] },
];

/**
 * The groups the watch command governs: each is shown when the agent's
 * watch settings trace it, and its checkbox runs the `trace` command that
 * turns it on or off. The other groups (print, messages, commands) are not
 * watch settings, so they are view filters kept in the debugger.
 */
export const WATCHED: Record<string, { on: (w: WatchSettings) => boolean; flags: string[] }> = {
  decisions: { on: (w) => w.decisions, flags: ["-d"] },
  phases: { on: (w) => w.phases, flags: ["-p"] },
  firings: {
    on: (w) => w.defaultRules || w.userRules || w.chunks || w.justifications || w.templates,
    flags: ["-D", "-u", "-c", "-j", "-T"],
  },
  wm: { on: (w) => w.wmes, flags: ["-w"] },
  prefs: { on: (w) => w.preferences, flags: ["-r"] },
};

/** The `trace` command that turns a watched group on or off. */
export function watchCommand(key: string, on: boolean): string {
  return ["trace", ...(WATCHED[key]?.flags ?? []).map((f) => (on ? f : `${f} remove`))].join(" ");
}

/** The watch level (0 to 5) these settings are exactly, if any. */
export function watchLevel(w: WatchSettings): number | null {
  const firings = [w.defaultRules, w.userRules, w.chunks, w.justifications, w.templates];
  const all = firings.every(Boolean);
  const none = !firings.some(Boolean);
  if (!all && !none) return null;
  const flags = [w.decisions, w.phases, all, w.wmes, w.preferences];
  const level = flags.filter(Boolean).length;
  // Levels are cumulative: watch 3 is decisions, phases and firings.
  return flags.every((f, i) => f === i < level) ? level : null;
}

export const WATCH_LEVELS = ["Nothing", "Decisions", "+ Phases", "+ Firings", "+ WM changes", "+ Preferences"];

/** The other groups, which are shown unless switched off in Settings. */
export const EXTRA_DEFAULT = ["print", "messages", "commands"];
const DEFAULT_EXTRAS = new Set(EXTRA_DEFAULT);

/** The fold switches (all but the lines folded by hand). */
export type FoldFlags = Omit<FoldSpec, "toggled">;
export const FOLD_DEFAULT: FoldFlags = { decisions: false, substates: false, phases: false, firings: false };

export const FOLD_OPTIONS: { key: keyof Omit<FoldSpec, "toggled">; label: string }[] = [
  { key: "substates", label: "Substates" },
  { key: "decisions", label: "Decisions" },
  { key: "phases", label: "Phases" },
  { key: "firings", label: "Firings" },
];

interface Props {
  client: CoreClient;
  threadId: number;
  /** Changes whenever the trace may have changed. */
  version: number;
  /** Runs a command in the interaction window (for clicks on links). */
  onCommand: (command: string) => void;
  /** Reports a message for the status line. */
  onNotice: (text: string) => void;
  /** Selects an identifier in every view. */
  onSelectId?: (id: string) => void;
  /** The selected identifier, marked wherever it appears. */
  selectedId?: string;
  /** A trace line to scroll to; `n` changes for each request. */
  locate?: { index: number; n: number };
  /** Opens a rule in the rule view; without it, a click prints the rule. */
  onRule?: (rule: string) => void;
  /** The groups not set by watch that are shown (from Settings). */
  extras?: Set<string>;
  /** What is folded (from Settings). */
  foldFlags?: FoldFlags;
  /** Changes when a command is entered: the view goes to the end to show it. */
  toEnd?: number;
  /** The earlier decision being looked back at: its lines are marked, later ones dimmed. */
  viewing?: number | null;
  /** Told the decision the trace has reached, each time it is read. */
  onDecision?: (decision: number) => void;
  /** Told the agent's watch level (null: settings that are no plain level). */
  onWatch?: (level: number | null) => void;
}

/**
 * The structured trace: a virtualized view of the core's trace records with
 * kind filters, folding, search and links. Only the visible rows are
 * fetched, so a trace of millions of lines scrolls like a short one.
 */
export function TraceView({
  client,
  threadId,
  version,
  onCommand,
  onNotice,
  onSelectId,
  selectedId,
  locate,
  onRule,
  extras = DEFAULT_EXTRAS,
  foldFlags = FOLD_DEFAULT,
  toEnd = 0,
  viewing = null,
  onDecision,
  onWatch,
}: Props) {
  // The agent's watch settings, as the core last reported them.
  const [watch, setWatch] = useState<WatchSettings | null>(null);
  const groups: Set<string> = useMemo(
    () =>
      new Set(
        KIND_GROUPS.filter((g) => {
          const w = WATCHED[g.key];
          // Until the core reports the settings, show what the kernel traces.
          return w ? !watch || w.on(watch) : extras.has(g.key);
        }).map((g) => g.key),
      ),
    [watch, extras],
  );
  const [fold, setFold] = useState<FoldSpec>(() => ({ ...foldFlags, toggled: [] }));
  // Switching a fold option (in Settings) resets the lines folded by hand.
  const [lastFlags, setLastFlags] = useState(foldFlags);
  if (lastFlags !== foldFlags) {
    setLastFlags(foldFlags);
    setFold({ ...foldFlags, toggled: [] });
  }
  const view: ViewSpec = useMemo(() => {
    // An empty list means every kind.
    const all = groups.size === KIND_GROUPS.length;
    const kinds: TraceKind[] = all
      ? []
      : [...new Set(KIND_GROUPS.filter((g) => groups.has(g.key)).flatMap((g) => g.kinds))];
    return { kinds, fold };
  }, [groups, fold]);
  const nothingShown = groups.size === 0;

  const scroller = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState(600);
  const [scrollTop, setScrollTop] = useState(0);
  const follow = useRef(true);
  // Whether the end of the trace is in view, for the Latest button.
  const [atEnd, setAtEnd] = useState(true);
  // Lines that arrived while the end was out of view.
  const [seenTotal, setSeenTotal] = useState(0);
  const pendingRow = useRef<number | null>(null);
  const [total, setTotal] = useState(0);
  const [rows, setRows] = useState<Map<number, TraceRow>>(new Map());
  const fetchSeq = useRef(0);

  // Search
  const [query, setQuery] = useState("");
  const [searchBy, setSearchBy] = useState<SearchBy>("text");
  const [hit, setHit] = useState<SearchResult | null>(null);

  // Hover tooltip for identifiers
  const [tip, setTip] = useState<{ x: number; y: number; text: string } | null>(null);
  const tipTimer = useRef<number | undefined>(undefined);

  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const measure = () => setHeight(el.clientHeight || 600);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const visibleCount = Math.ceil(height / ROW_HEIGHT) + 1;

  const fetchWindow = useCallback(
    async (start: number | undefined) => {
      const seq = ++fetchSeq.current;
      const count = visibleCount + 2 * OVERSCAN;
      try {
        if (nothingShown) {
          // Nothing to show, but the watch settings may change.
          const w = await client.request<TraceWindow>("soar/trace", { threadId, view, count: 0 });
          if (seq !== fetchSeq.current) return;
          const reported = w.userTrace ?? null;
          setWatch((old) => (JSON.stringify(old) === JSON.stringify(reported) ? old : reported));
          setTotal(0);
          setRows(new Map());
          return;
        }
        const w = await client.request<TraceWindow>("soar/trace", {
          threadId,
          view,
          start: start === undefined ? undefined : Math.max(0, start - OVERSCAN),
          count,
        });
        if (seq !== fetchSeq.current) return;
        const reported = w.userTrace ?? null;
        setWatch((old) => (JSON.stringify(old) === JSON.stringify(reported) ? old : reported));
        onDecision?.(w.decision);
        const map = new Map<number, TraceRow>();
        w.rows.forEach((r, i) => map.set(w.start + i, r));
        setTotal(w.total);
        setRows(map);
      } catch (e) {
        if (seq === fetchSeq.current) onNotice(String(e));
      }
    },
    [client, threadId, view, nothingShown, visibleCount, onNotice, onDecision],
  );

  useEffect(() => {
    if (watch) onWatch?.(watchLevel(watch));
  }, [watch, onWatch]);

  // Refetch when the trace or the view changes.
  useEffect(() => {
    const target = pendingRow.current ?? Math.floor(scrollTop / ROW_HEIGHT);
    void fetchWindow(follow.current ? undefined : target - (pendingRow.current === null ? 0 : Math.floor(visibleCount / 2)));
    // scrollTop is read, not followed: scrolling fetches on its own below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fetchWindow, version]);

  // Keep the end in view while following; otherwise scroll to a row asked
  // for (a search hit) once the view is long enough to hold it.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    if (follow.current) {
      el.scrollTop = total * ROW_HEIGHT;
    } else if (pendingRow.current !== null && pendingRow.current < total) {
      const top = Math.max(0, pendingRow.current * ROW_HEIGHT - height / 2);
      pendingRow.current = null;
      el.scrollTop = top;
    }
  }, [total, rows, height]);

  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    setScrollTop(el.scrollTop);
    follow.current = el.scrollTop + el.clientHeight >= el.scrollHeight - ROW_HEIGHT;
    setAtEnd(follow.current);
    const first = Math.floor(el.scrollTop / ROW_HEIGHT);
    const missing = !rows.has(first) || !rows.has(Math.min(total - 1, first + visibleCount));
    if (missing) void fetchWindow(first);
  };

  const scrollToRow = (row: number, refetch: boolean) => {
    follow.current = false;
    setAtEnd(false);
    pendingRow.current = row;
    if (refetch) void fetchWindow(row - Math.floor(visibleCount / 2));
  };

  const goToEnd = useCallback(() => {
    follow.current = true;
    pendingRow.current = null;
    setAtEnd(true);
    const el = scroller.current;
    if (el) el.scrollTop = el.scrollHeight;
    void fetchWindow(undefined);
  }, [fetchWindow]);

  // A command was entered: show its echo and output, wherever the view was.
  const seenToEnd = useRef(toEnd);
  useEffect(() => {
    if (toEnd === seenToEnd.current) return;
    seenToEnd.current = toEnd;
    goToEnd();
  }, [toEnd, goToEnd]);

  // Count from here the lines that arrive while the end is out of view.
  if (atEnd && seenTotal !== total) setSeenTotal(total);

  // Scroll to a line another view asked for (a state's start).
  useEffect(() => {
    if (!locate) return;
    client
      .request<{ row: number | null }>("soar/traceLocate", { threadId, view, index: locate.index })
      .then((r) => {
        if (r.row !== null) scrollToRow(r.row, true);
        else onNotice("That line is folded or filtered out of the trace view.");
      })
      .catch((e: unknown) => onNotice(String(e)));
    // Only a new request scrolls.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [locate]);

  const toggleFold = (index: number) => {
    setFold((f) => {
      const toggled = f.toggled.includes(index)
        ? f.toggled.filter((t) => t !== index)
        : [...f.toggled, index];
      return { ...f, toggled };
    });
  };

  /** One past the trace line at the bottom of the view, if it has been read. */
  const bottomIndex = (): number | undefined => {
    const bottom = Math.floor((scrollTop + height) / ROW_HEIGHT);
    for (let i = Math.min(bottom, total - 1); i >= 0 && i > bottom - 200; i--) {
      const r = rows.get(i);
      if (r) return r.index + 1;
    }
    return undefined;
  };

  const search = async (backwards: boolean) => {
    if (!query) return;
    try {
      const r = await client.request<SearchResult>("soar/traceSearch", {
        threadId,
        query,
        by: searchBy,
        // A new search looks back from the lines on screen, where the user
        // is reading; the arrows then move from match to match.
        from: hit?.index ?? bottomIndex(),
        backwards: hit ? backwards : true,
        view,
      });
      setHit(r);
      if (r.unfold.length > 0) {
        setFold((f) => {
          const toggled = new Set(f.toggled);
          for (const i of r.unfold) {
            if (toggled.has(i)) toggled.delete(i);
            else toggled.add(i);
          }
          return { ...f, toggled: [...toggled] };
        });
      }
      // Unfolding refetches the view by itself.
      if (r.row !== null) scrollToRow(r.row, r.unfold.length === 0);
      else if (r.total === 0) onNotice(`No matches for ${query}`);
    } catch (e) {
      onNotice(String(e));
    }
  };

  // The same text as Export, but on the clipboard.
  const copyTrace = async () => {
    // An empty list of kinds would mean every kind.
    if (nothingShown || total === 0) {
      onNotice("The trace shows no lines to copy.");
      return;
    }
    try {
      const reply = client.request<{ text: string; lines: number }>("soar/traceExport", {
        threadId,
        view,
        returnText: true,
      });
      await copyText(reply.then((r) => r.text));
      const { lines } = await reply;
      onNotice(`Copied ${lines.toLocaleString()} line${lines === 1 ? "" : "s"} of the trace`);
    } catch (e) {
      onNotice(`Could not copy the trace: ${String(e)}`);
    }
  };

  const exportTrace = async () => {
    try {
      const r = await client.request<{ path: string; lines: number }>("soar/traceExport", {
        threadId,
        view,
      });
      onNotice(`Exported ${r.lines} lines to ${r.path}`);
    } catch (e) {
      onNotice(String(e));
    }
  };

  const clearTrace = async () => {
    await client.request("soar/traceClear", { threadId }).catch((e: unknown) => onNotice(String(e)));
    setFold((f) => ({ ...f, toggled: [] }));
    setHit(null);
  };

  const hoverId = (id: string, e: React.MouseEvent) => {
    const { clientX: x, clientY: y } = e;
    window.clearTimeout(tipTimer.current);
    tipTimer.current = window.setTimeout(() => {
      client
        .request<{ result: string }>("evaluate", {
          expression: `print ${id}`,
          context: "hover",
          threadId,
        })
        .then((r) => setTip({ x, y, text: r.result.trim() }))
        .catch(() => {});
    }, 400);
  };
  const leaveId = () => {
    window.clearTimeout(tipTimer.current);
    setTip(null);
  };

  const first = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN);
  const last = Math.min(total, Math.floor(scrollTop / ROW_HEIGHT) + visibleCount + OVERSCAN);
  const visible: [number, TraceRow][] = [];
  for (let i = first; i < last; i++) {
    const r = rows.get(i);
    if (r) visible.push([i, r]);
  }

  return (
    <div className="trace-view">
      <div className="trace-toolbar" role="toolbar" aria-label="Trace tools">
        <form
          className="group search"
          onSubmit={(e) => {
            e.preventDefault();
            void search(false);
          }}
        >
          <select
            aria-label="Search by"
            value={searchBy}
            onChange={(e) => {
              setSearchBy(e.target.value as SearchBy);
              setHit(null);
            }}
          >
            <option value="text">Text</option>
            <option value="rule">Rule</option>
            <option value="operator">Operator</option>
            <option value="identifier">Identifier</option>
          </select>
          <input
            aria-label="Search trace"
            placeholder="Search"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setHit(null);
            }}
          />
          <button type="button" title="Previous match" onClick={() => void search(true)}>
            ↑
          </button>
          <button type="submit" title="Next match">
            ↓
          </button>
          {hit && (
            <span className="hits">{hit.total === 0 ? "no matches" : `${hit.ordinal} of ${hit.total}`}</span>
          )}
        </form>
        <span className="group end">
          <button type="button" onClick={() => void copyTrace()} title="Copy the visible trace to the clipboard, folds as shown">
            Copy
          </button>
          <button type="button" onClick={() => void exportTrace()} title="Write the visible trace to a text file">
            Export
          </button>
          <button type="button" onClick={() => void clearTrace()}>
            Clear
          </button>
        </span>
      </div>
      <div className="trace" aria-label="Trace" ref={scroller} onScroll={onScroll}>
        <div className="trace-spacer" style={{ height: total * ROW_HEIGHT }}>
          {visible.map(([pos, r]) => (
            <TraceLine
              key={r.index}
              row={r}
              top={pos * ROW_HEIGHT}
              isHit={hit?.index === r.index}
              when={viewing === null ? undefined : r.decision === viewing ? "viewed" : r.decision > viewing ? "later" : undefined}
              onToggle={() => toggleFold(r.index)}
              onCommand={onCommand}
              onOpenFile={(path, line) =>
                void client.request("soar/openFile", { path, line }).catch((e: unknown) => onNotice(String(e)))
              }
              onHoverId={hoverId}
              onLeaveId={leaveId}
              onSelectId={onSelectId}
              selectedId={selectedId}
              onRule={onRule}
            />
          ))}
        </div>
      </div>
      {!atEnd && (
        <button type="button" className="trace-latest" title="Go to the end of the trace" onClick={goToEnd}>
          ↓ Latest{total > seenTotal ? ` · ${(total - seenTotal).toLocaleString()} new line${total - seenTotal === 1 ? "" : "s"}` : ""}
        </button>
      )}
      {tip && (
        <pre className="tooltip" style={{ left: tip.x + 12, top: tip.y + 12 }}>
          {tip.text}
        </pre>
      )}
    </div>
  );
}

interface LineProps {
  row: TraceRow;
  top: number;
  isHit: boolean;
  /** While looking back: the line is of the decision viewed, or of a later one. */
  when?: "viewed" | "later";
  onToggle: () => void;
  onCommand: (command: string) => void;
  onOpenFile: (path: string, line: number) => void;
  onHoverId: (id: string, e: React.MouseEvent) => void;
  onLeaveId: () => void;
  onSelectId?: (id: string) => void;
  selectedId?: string;
  onRule?: (rule: string) => void;
}

function TraceLine({
  row,
  top,
  isHit,
  when,
  onToggle,
  onCommand,
  onOpenFile,
  onHoverId,
  onLeaveId,
  onSelectId,
  selectedId,
  onRule,
}: LineProps) {
  const folded = (row.hidden ?? 0) > 0;
  const prefix =
    row.kind === "decision" || row.kind === "state"
      ? `${String(row.decision).padStart(5)}: `
      : row.kind === "command"
        ? "> "
        : "";
  const [firstLine = "", ...more] = row.text.split("\n");
  let body: React.ReactNode;
  if ((row.kind === "firing" || row.kind === "retraction") && row.rule) {
    const verb = firstLine.slice(0, firstLine.length - row.rule.length);
    body = (
      <>
        {verb}
        <a
          className="rule"
          onClick={() => (onRule ? onRule(row.rule!) : onCommand(`print ${row.rule}`))}
          title={onRule ? "Open this rule" : "Print this rule"}
        >
          {row.rule}
        </a>
      </>
    );
  } else {
    body = tokenize(firstLine).map((t, i) => {
      if (t.kind === "id")
        return (
          <a
            key={i}
            className={`id${t.text === selectedId ? " selected" : ""}`}
            title={onSelectId ? "Click to select; Shift-click to print" : undefined}
            onClick={(e) =>
              onSelectId && !e.shiftKey ? onSelectId(t.text) : onCommand(`print ${t.text}`)
            }
            onMouseEnter={(e) => onHoverId(t.text, e)}
            onMouseLeave={onLeaveId}
          >
            {t.text}
          </a>
        );
      if (t.kind === "file")
        return (
          <a key={i} className="file" onClick={() => onOpenFile(t.path, t.line)} title="Open the file">
            {t.text}
          </a>
        );
      return <span key={i}>{t.text}</span>;
    });
  }
  return (
    <div
      className={`line k-${row.kind}${isHit ? " hit" : ""}${when ? ` ${when}` : ""}${row.abandoned ? " abandoned" : ""}`}
      style={{ top, paddingLeft: 4 + Math.min(row.level, MAX_INDENT) * INDENT }}
      title={
        more.length > 0 ? row.text : row.abandoned ? "Undone: the agent was stepped back to before this line" : undefined
      }
      data-index={row.index}
    >
      {row.foldable ? (
        <button
          type="button"
          className="fold"
          aria-label={folded ? "Unfold line" : "Fold line"}
          aria-expanded={!folded}
          onClick={onToggle}
        >
          {folded ? "▸" : "▾"}
        </button>
      ) : (
        <span className="fold" />
      )}
      {row.level > MAX_INDENT && (
        <span className="deep" title={`${row.level} levels down; lines are indented for the first ${MAX_INDENT} only`}>
          {row.level}›
        </span>
      )}
      <span className="prefix">{prefix}</span>
      {body}
      {more.length > 0 && <span className="more"> (+{more.length} lines)</span>}
      {folded && <span className="hidden-count"> … {row.hidden} lines</span>}
    </div>
  );
}
