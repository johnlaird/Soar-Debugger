// Stage 2 views: goal stack and the inspector (working memory
// as a tree or graph, and operator preferences). They all follow one
// selection, shared with the trace.

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CoreClient } from "./protocol";
import { RuleMatches } from "./RuleMatches";
import { WrappingRuleName, act } from "./links";
import {
  FOLD_RUN,
  desiredsOf,
  foldStack,
  type StackRow,
  isIdentifier,
  matchPattern,
  parsePattern,
  type Candidate,
  type DesiredGroup,
  type DesiredStatus,
  type PatternHit,
  type Selection,
  type Wme,
  type WmeSupport,
  type WmIndex,
} from "./state";

type Select = (s: Selection) => void;

function IdLink({ id, selected, onSelect }: { id: string; selected?: string; onSelect: Select }) {
  return (
    <a className={`id${id === selected ? " selected" : ""}`} {...act(() => onSelect({ id }))}>
      {id}
    </a>
  );
}

/** A value: identifiers are links, constants plain text. */
function Value({ value, selected, onSelect }: { value: string; selected?: string; onSelect: Select }) {
  return isIdentifier(value) ? (
    <IdLink id={value} selected={selected} onSelect={onSelect} />
  ) : (
    <span className="const">{value}</span>
  );
}

// ---- Goal stack ----

/** States are indented by depth up to this many levels. */
const STACK_INDENT_LEVELS = 8;

export function GoalStack({
  index,
  selection,
  onSelect,
  onLocate,
  onStopOnOperator,
}: {
  index: WmIndex | null;
  selection: Selection;
  onSelect: Select;
  /** Shows a trace line. */
  onLocate: (traceIndex: number) => void;
  /** Adds a breakpoint on an operator's name. */
  onStopOnOperator?: (name: string) => void;
}) {
  // Long runs of the same impasse fold to one line until opened.
  const [openRuns, setOpenRuns] = useState(false);
  const stack = index?.view.stack ?? [];
  const rows: StackRow[] = openRuns ? stack.map((state) => ({ kind: "state", state })) : foldStack(stack, selection.id);
  const folded = rows.some((r) => r.kind === "run");
  // Each level is indented a little, up to a limit; deeper ones show their depth.
  const indent = (depth: number) => Math.min(depth - 1, STACK_INDENT_LEVELS) * 10;
  return (
    <section className="panel goal-stack" aria-label="State stack">
      <h2>
        State stack
        {stack.length > 1 && <span className="muted count"> {stack.length} states</span>}
        {(folded || openRuns) && stack.length >= FOLD_RUN && (
          <button type="button" className="link" onClick={() => setOpenRuns((o) => !o)}>
            {openRuns ? "fold repeats" : "show all"}
          </button>
        )}
      </h2>
      {!index ? (
        <p className="muted">Stopped agents show their states here.</p>
      ) : (
        <ol>
          {rows.map((row) => {
            if (row.kind === "run") {
              const first = row.states[0]!;
              const last = row.states[row.states.length - 1]!;
              return (
                <li key={`run-${first.id}`} className="run" style={{ paddingLeft: indent(first.depth) }}>
                  <a
                    title={`${first.id} to ${last.id} (depths ${first.depth} to ${last.depth}): click to show them all`}
                    onClick={() => setOpenRuns(true)}
                  >
                    ⋮ {row.states.length} more × {row.impasse}
                  </a>
                </li>
              );
            }
            const s = row.state;
            return (
              <li
                key={s.id}
                className={selection.id === s.id ? "current" : undefined}
                style={{ paddingLeft: indent(s.depth) }}
              >
                {s.depth - 1 > STACK_INDENT_LEVELS && (
                  <span className="deep" title={`Depth ${s.depth}`}>
                    {s.depth}›
                  </span>
                )}
                <a
                  className="state-tag"
                  title={
                    s.startDecision !== undefined
                      ? `Started at decision ${s.startDecision}: click to show it in the trace`
                      : undefined
                  }
                  {...act(() => s.traceIndex !== undefined && onLocate(s.traceIndex))}
                >
                  S:
                </a>{" "}
                <IdLink id={s.id} selected={selection.id} onSelect={onSelect} />
                {s.impasse && <span className="impasse"> {s.impasse}</span>}
                {s.operator && (
                  <div className="operator" style={{ paddingLeft: 12 }}>
                    O:{" "}
                    <a
                      className={`id${selection.id === s.operator.id ? " selected" : ""}`}
                      title="Show its preferences"
                      {...act(() => onSelect({ id: s.operator!.id, prefState: s.id }))}
                    >
                      {s.operator.id}
                    </a>{" "}
                    ({s.operator.name})
                    {onStopOnOperator && (
                      <button
                        type="button"
                        className="stop-on"
                        title={`Add a breakpoint: stop when operator ${s.operator.name} is selected`}
                        aria-label={`Stop when operator ${s.operator.name} is selected`}
                        onClick={() => onStopOnOperator(s.operator!.name)}
                      >
                        ●
                      </button>
                    )}
                  </div>
                )}
                {!s.operator && (
                  <div className="operator muted" style={{ paddingLeft: 12 }}>
                    <a title="Show the preferences in this state" {...act(() => onSelect({ prefState: s.id, id: selection.id }))}>
                      no operator
                    </a>
                  </div>
                )}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}

// ---- Desireds ----

const STATUS_SIGN: Record<DesiredStatus, string> = { achieved: "✓", unachieved: "○", failed: "✗", unmarked: "?" };
const STATUS_TEXT: Record<DesiredStatus, string> = {
  achieved: "achieved",
  unachieved: "not achieved",
  failed: "failed",
  unmarked: "marked neither achieved nor unachieved",
};
const GROUP_TITLE: Record<DesiredGroup["kind"], string> = {
  desireds: "",
  desired: "",
  "termination-desireds": "Ends the loop when achieved",
};

/**
 * The desireds of one state: the one last clicked in the stack, or the
 * lowest that has any (selection and evaluation substates often have
 * none, and the panel would keep going blank). Selecting anything else leaves it where it is, so the identifiers
 * listed here can be looked at in the inspector.
 */
export function DesiredsPanel({
  index,
  selection,
  onSelect,
}: {
  index: WmIndex | null;
  selection: Selection;
  onSelect: Select;
}) {
  const stack = index?.view.stack ?? [];
  const bottom = index?.bottomState();
  const inStack = (id: string | undefined) => id !== undefined && stack.some((s) => s.id === id);
  // The state that was clicked; null follows the lowest one.
  const [picked, setPicked] = useState<string | null>(null);
  const [seen, setSeen] = useState(selection);
  if (selection !== seen) {
    setSeen(selection);
    const state = [selection.prefState, selection.id].find(inStack);
    if (state !== undefined) setPicked(state === bottom ? null : state);
    else if (selection.id === undefined && selection.prefState === undefined) setPicked(null);
  }
  /** The lowest state with desireds, counting up from one. */
  const lowestWithSome = (from: string | undefined) => {
    if (!index || from === undefined) return undefined;
    const at = stack.findIndex((s) => s.id === from);
    return stack
      .slice(0, at + 1)
      .reverse()
      .find((s) => desiredsOf(index, s.id).length > 0)?.id;
  };
  const clicked = picked !== null && inStack(picked) ? picked : undefined;
  const state = clicked ?? lowestWithSome(bottom) ?? bottom;
  const groups = index && state !== undefined ? desiredsOf(index, state) : [];
  const nearest = groups.length === 0 ? lowestWithSome(state) : undefined;
  const all = groups.filter((g) => g.kind !== "termination-desireds").flatMap((g) => g.desireds);
  const achieved = all.filter((d) => d.status === "achieved").length;

  return (
    <section className="panel desireds" aria-label="Desireds">
      <h2>
        Desireds
        {state !== undefined && (
          <span className="muted count">
            {" "}
            of {state}
            {all.length > 0 && ` · ${achieved} of ${all.length} achieved`}
          </span>
        )}
        {clicked !== undefined && (
          <button type="button" className="link" title="Follow the lowest state again" onClick={() => setPicked(null)}>
            lowest
          </button>
        )}
      </h2>
      {clicked === undefined && state !== bottom && <p className="muted lowest-note">The lowest state, {bottom}, has none.</p>}
      {!index ? (
        <p className="muted">Stopped agents show their desireds here.</p>
      ) : groups.length === 0 ? (
        <p className="muted">
          {state} has no desireds.
          {nearest !== undefined && (
            <>
              {" "}
              Nearest above:{" "}
              <a className="id" {...act(() => setPicked(nearest))}>
                {nearest}
              </a>
            </>
          )}
        </p>
      ) : (
        groups.map((g) => (
          <div key={g.id ?? g.kind} className="desired-group">
            {(GROUP_TITLE[g.kind] || g.standing || g.outcome === "failed") && (
              <div className="muted">
                {GROUP_TITLE[g.kind]}
                {g.standing && <span title="Conditions to keep, not a goal to reach">Standing</span>}
                {g.outcome === "failed" && <span className="desired-failed"> The state marks these as failed.</span>}
              </div>
            )}
            <ul>
              {g.desireds.map((d) => (
                <li key={d.id} className={`desired-${d.status}`}>
                  <span className="sign" role="img" aria-label={STATUS_TEXT[d.status]} title={STATUS_TEXT[d.status]}>
                    {STATUS_SIGN[d.status]}
                  </span>
                  <span>
                    <Value value={d.id} selected={selection.id} onSelect={onSelect} /> {d.text}
                    {d.alternatives.length > 0 && <span className="muted"> or {d.alternatives.join(", ")}</span>}
                  </span>
                </li>
              ))}
            </ul>
          </div>
        ))
      )}
    </section>
  );
}

// ---- Inspector ----

type Tab = "wm" | "prefs" | "matches";

export function Inspector({
  client,
  threadId,
  index,
  selection,
  onSelect,
  onRule,
  onMatchRule,
  version,
  matchRule,
  onOpenInRules,
  printDepth = 2,
}: {
  client: CoreClient;
  threadId: number;
  index: WmIndex | null;
  selection: Selection;
  onSelect: Select;
  /** Opens a rule in the Rules layout. */
  onRule: (rule: string) => void;
  /** Shows a rule's matches in the Rule matches tab. */
  onMatchRule: (rule: string) => void;
  /** Changes at every stop. */
  version: number;
  /** The rule whose matches are shown; `n` changes each time one is picked. */
  matchRule?: { name: string; n: number };
  onOpenInRules: (rule: string) => void;
  /** How many levels the working-memory tree opens (from Settings). */
  printDepth?: number;
}) {
  const [tab, setTab] = useState<Tab>("wm");
  // Picking a rule in the Rule matches tab opens it.
  const [seenRule, setSeenRule] = useState(matchRule?.n);
  if (matchRule?.n !== seenRule) {
    setSeenRule(matchRule?.n);
    if (matchRule) setTab("matches");
  }
  // Clicking an operator in the goal stack opens its preferences; selecting
  // any other identifier (in the trace, the stack or a rule's matches)
  // shows it in working memory, whichever tab was open.
  const [seenPref, setSeenPref] = useState(selection.prefState);
  const [seenId, setSeenId] = useState(selection.id);
  if (selection.prefState !== seenPref || selection.id !== seenId) {
    const prefs = selection.prefState !== seenPref && selection.prefState !== undefined;
    const id = selection.id !== seenId && selection.id !== undefined;
    setSeenPref(selection.prefState);
    setSeenId(selection.id);
    if (prefs) setTab("prefs");
    else if (id) setTab("wm");
  }
  // While looking back, these two tabs still show the agent as it is now.
  const past = index?.view.lookingBack === true;

  return (
    <section className="panel inspector" aria-label="Inspector">
      <div className="tabs" role="tablist">
        <button type="button" role="tab" aria-selected={tab === "wm"} onClick={() => setTab("wm")}>
          Working memory
        </button>
        <button type="button" role="tab" aria-selected={tab === "prefs"} onClick={() => setTab("prefs")}>
          Preferences{past && <span className="now-tag"> now</span>}
        </button>
        <button type="button" role="tab" aria-selected={tab === "matches"} onClick={() => setTab("matches")}>
          Rule matches{past && <span className="now-tag"> now</span>}
        </button>
      </div>
      {tab === "matches" ? (
        <RuleMatches
          client={client}
          threadId={threadId}
          version={version}
          rule={matchRule?.name ?? null}
          onRule={onMatchRule}
          onOpenInRules={onOpenInRules}
          onSelectId={(id) => onSelect({ id })}
        />
      ) : !index ? (
        <p className="muted">Working memory is read when the agent stops.</p>
      ) : tab === "wm" ? null : (
        <Preferences
          client={client}
          threadId={threadId}
          index={index}
          selection={selection}
          onSelect={onSelect}
          onRule={onRule}
        />
      )}
      {/* Kept while another tab shows, so its pins, filter, pattern, graph and Back stay. */}
      {index && (
        <div className="wm-keep" hidden={tab !== "wm"}>
          <WorkingMemory
            client={client}
            printDepth={printDepth}
            threadId={threadId}
            index={index}
            selection={selection}
            onSelect={onSelect}
            onRule={onRule}
          />
        </div>
      )}
    </section>
  );
}

const PINS_KEY = "soar-debugger.pins";

function loadPins(): string[] {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(PINS_KEY) ?? "[]");
    return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string").slice(0, 20) : [];
  } catch {
    return [];
  }
}

/** How many roots Back remembers. */
const TRAIL_MAX = 100;

function WorkingMemory({
  client,
  printDepth,
  threadId,
  index,
  selection,
  onSelect,
  onRule,
}: {
  client: CoreClient;
  printDepth: number;
  threadId: number;
  index: WmIndex;
  selection: Selection;
  onSelect: Select;
  onRule: (rule: string) => void;
}) {
  const root = selection.id && index.present(selection.id) ? selection.id : (index.bottomState() ?? "S1");
  const [graph, setGraph] = useState(false);
  // The graph spread over the middle of the window: the inspector is narrow for it.
  const [wide, setWideRaw] = useState(false);
  const setWide = (change: boolean | ((w: boolean) => boolean)) => {
    const next = typeof change === "function" ? change(wide) : change;
    setWideRaw(next);
    document.querySelector(".panel.inspector")?.closest(".right")?.classList.toggle("wide-graph", next);
  };
  // The roots seen on the way here, the present one last, for Back. A root
  // nobody picked (the default one) only takes the place of the last.
  const [trail, setTrail] = useState({ threadId, ids: [root] });
  if (trail.threadId !== threadId) setTrail({ threadId, ids: [root] });
  else if (trail.ids[trail.ids.length - 1] !== root) {
    const kept = selection.id === root ? trail.ids : trail.ids.slice(0, -1);
    setTrail({ threadId, ids: [...kept, root].slice(-TRAIL_MAX) });
  }
  const backTo = trail.ids.filter((id) => id !== root && index.present(id)).pop();
  const back = () => {
    if (backTo === undefined) return;
    setTrail({ threadId, ids: trail.ids.slice(0, trail.ids.lastIndexOf(backTo) + 1) });
    onSelect({ id: backTo });
  };
  // Pinned identifiers are kept between sessions (the input link is I2 in every run).
  const [pins, setPinsRaw] = useState<string[]>(loadPins);
  const setPins = (change: (pins: string[]) => string[]) =>
    setPinsRaw((p) => {
      const next = change(p);
      try {
        localStorage.setItem(PINS_KEY, JSON.stringify(next));
      } catch {
        // Then the pins last for this session only.
      }
      return next;
    });
  const [filter, setFilter] = useState("");
  const [patternText, setPatternText] = useState("");
  const [hits, setHits] = useState<PatternHit[] | null>(null);
  const [patternError, setPatternError] = useState<string | null>(null);
  const [support, setSupport] = useState<Map<string, WmeSupport>>(new Map());

  // Support of the root's WMEs: which rule made each, o- or i-support.
  const pastView = index.view.lookingBack === true;
  useEffect(() => {
    let cancelled = false;
    // The kernel knows support only for working memory as it is now.
    if (pastView) return;
    client
      .request<{ support: WmeSupport[] }>("soar/wmeSupport", { threadId, id: root })
      .then((r) => {
        if (cancelled) return;
        setSupport(new Map(r.support.map((s) => [`${s.id} ${s.attr} ${s.value}`, s])));
      })
      .catch(() => !cancelled && setSupport(new Map()));
    return () => {
      cancelled = true;
    };
  }, [client, threadId, root, index, pastView]);

  // Pattern hits follow working memory as it changes.
  const pattern = useMemo(() => (hits === null ? null : parsePattern(patternText)), [hits, patternText]);
  const liveHits = useMemo(() => (pattern ? matchPattern(index, pattern) : hits), [pattern, index, hits]);
  const hitTags = useMemo(() => new Set((liveHits ?? []).map((h) => h.wme.timetag)), [liveHits]);

  const search = () => {
    const p = parsePattern(patternText);
    if (!p) {
      setPatternError("A pattern looks like (<s> ^desired.jug <j>)");
      setHits(null);
      return;
    }
    setPatternError(null);
    setHits(matchPattern(index, p));
  };

  const since = index.view.since;
  return (
    <div className="wm">
      <div className="wm-tools">
        <button
          type="button"
          disabled={backTo === undefined}
          title={backTo === undefined ? "Back to the identifier shown before" : `Back to ${backTo}`}
          onClick={back}
        >
          ‹ Back
        </button>
        <span>
          Root <IdLink id={root} selected={selection.id} onSelect={onSelect} />
        </span>
        {graph && (
          <button
            type="button"
            aria-pressed={wide}
            title={wide ? "Put the graph back in the inspector" : "Show the graph over the trace, with room for more levels"}
            onClick={() => setWide((w) => !w)}
          >
            {wide ? "Narrow" : "Wide"}
          </button>
        )}
        <button type="button" aria-pressed={graph} onClick={() => (setGraph((g) => !g), setWide(false))}>
          {graph ? "Tree" : "Graph"}
        </button>
        <button
          type="button"
          disabled={pins.includes(root)}
          title="Keep this identifier in view"
          onClick={() => setPins((p) => [...p, root])}
        >
          Pin
        </button>
        <input
          aria-label="Filter by attribute"
          placeholder="Filter ^attribute"
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
        />
      </div>
      <div className="wm-tools">
        <input
          className="pattern"
          aria-label="WME pattern"
          placeholder="(<s> ^desired.jug <j>)"
          value={patternText}
          onChange={(e) => setPatternText(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && search()}
        />
        <button type="button" onClick={search}>
          Find
        </button>
        {liveHits && (
          <button type="button" onClick={() => setHits(null)}>
            Clear
          </button>
        )}
      </div>
      {patternError && <p className="error">{patternError}</p>}
      {liveHits && (
        <div className="pattern-hits">
          <span className="muted">{liveHits.length} matching WMEs</span>
          <ul>
            {liveHits.slice(0, 50).map((h) => (
              <li key={h.wme.timetag}>
                (<IdLink id={h.wme.id} selected={selection.id} onSelect={onSelect} /> ^{h.wme.attr}{" "}
                <Value value={h.wme.value} selected={selection.id} onSelect={onSelect} />)
              </li>
            ))}
          </ul>
        </div>
      )}
      <p className="muted changes">
        Decision {index.view.decision}
        {since !== undefined ? ` · changes since decision ${since}` : ""}
      </p>
      {pins
        .filter((p) => p !== root)
        .map((p) => (
          <div key={p} className="pinned">
            <div className="pin-head">
              Pinned <IdLink id={p} selected={selection.id} onSelect={onSelect} />
              <button
                type="button"
                aria-label={`Unpin ${p}`}
                onClick={() => setPins((ps) => ps.filter((x) => x !== p))}
              >
                ×
              </button>
            </div>
            {index.has(p) ? (
              <WmTree
                key={printDepth}
                depth={printDepth}
                index={index}
                root={p}
                filter={filter}
                hitTags={hitTags}
                selected={selection.id}
                onSelect={onSelect}
              />
            ) : (
              <p className="muted">Not in working memory now.</p>
            )}
          </div>
        ))}
      {!index.has(root) && <p className="muted">{root} has no WMEs of its own.</p>}
      {graph ? (
        <WmGraph index={index} root={root} selected={selection.id} onSelect={onSelect} />
      ) : (
        <WmTree
          key={printDepth}
          depth={printDepth}
          index={index}
          root={root}
          filter={filter}
          hitTags={hitTags}
          selected={selection.id}
          onSelect={onSelect}
          support={pastView ? undefined : support}
          onRule={onRule}
        />
      )}
    </div>
  );
}

interface TreeProps {
  index: WmIndex;
  root: string;
  filter: string;
  hitTags: Set<number>;
  selected?: string;
  onSelect: Select;
  support?: Map<string, WmeSupport>;
  onRule?: (rule: string) => void;
}

/** Rows opened without being asked for stay under this, however bushy the structure. */
const AUTO_ROWS = 2000;

function attrFilter(filter: string): (w: Wme) => boolean {
  const f = filter.trim().replace(/^\^/, "");
  return (w) => !f || w.attr.includes(f);
}

function rowKey(path: string[], w: Wme): string {
  return `${path.join(".")}|${w.timetag}`;
}

/**
 * The rows open at first so that `depth` levels show, as `print --depth`
 * would: level by level, each identifier opened only where it comes first.
 */
export function openToDepth(index: WmIndex, root: string, depth: number, filter = ""): Set<string> {
  const keep = attrFilter(filter);
  const open = new Set<string>();
  const seen = new Set([root]);
  let rows = index.children(root).length;
  let level: string[][] = [[root]];
  for (let d = 1; d < depth && level.length > 0; d++) {
    const next: string[][] = [];
    for (const path of level) {
      for (const w of index.children(path[path.length - 1]!)) {
        if (w.acceptable || seen.has(w.value) || !index.has(w.value) || !keep(w)) continue;
        rows += index.children(w.value).length;
        if (rows > AUTO_ROWS) return open;
        seen.add(w.value);
        open.add(rowKey(path, w));
        next.push([...path, w.value]);
      }
    }
    level = next;
  }
  return open;
}

/**
 * An identifier's WMEs as an expandable tree, open to `depth` levels until
 * a row is opened or closed by hand; cycles show as links.
 */
export function WmTree({ depth = 1, ...props }: TreeProps & { depth?: number }) {
  const { index, root, filter } = props;
  const auto = useMemo(() => openToDepth(index, root, depth, filter), [index, root, depth, filter]);
  const [byHand, setByHand] = useState<Map<string, boolean>>(new Map());
  const isOpen = (key: string) => byHand.get(key) ?? auto.has(key);
  const toggle = (key: string) => setByHand((m) => new Map(m).set(key, !isOpen(key)));
  return (
    <ul className="wm-tree" role="tree">
      <WmChildren {...props} id={root} path={[root]} isOpen={isOpen} toggle={toggle} />
    </ul>
  );
}

function WmChildren({
  index,
  id,
  path,
  isOpen: rowOpen,
  toggle,
  filter,
  hitTags,
  selected,
  onSelect,
  support,
  onRule,
}: TreeProps & { id: string; path: string[]; isOpen: (k: string) => boolean; toggle: (k: string) => void }) {
  const keep = attrFilter(filter);
  const rows: { w: Wme; removed: boolean }[] = [
    ...index
      .children(id)
      .filter(keep)
      .map((w) => ({ w, removed: false })),
    ...index
      .removed(id)
      .filter(keep)
      .map((w) => ({ w, removed: true })),
  ];
  return (
    <>
      {rows.map(({ w, removed }) => {
        const key = rowKey(path, w);
        const expandable = !removed && !w.acceptable && index.has(w.value);
        const cycle = path.includes(w.value);
        const isOpen = expandable && !cycle && rowOpen(key);
        const sup = path.length === 1 ? support?.get(`${w.id} ${w.attr} ${w.value}`) : undefined;
        const cls = [
          "wme",
          removed ? "removed" : index.added.has(w.timetag) ? "added" : "",
          w.acceptable ? "acceptable" : "",
          hitTags.has(w.timetag) ? "hit" : "",
        ]
          .filter(Boolean)
          .join(" ");
        return (
          <li key={key} className={cls} role="treeitem" aria-expanded={expandable && !cycle ? isOpen : undefined}>
            {expandable && !cycle ? (
              <button
                type="button"
                className="fold"
                onClick={() => toggle(key)}
                aria-label={isOpen ? "Collapse" : "Expand"}
              >
                {isOpen ? "▾" : "▸"}
              </button>
            ) : (
              <span className="fold" />
            )}
            <span className="attr">^{w.attr}</span> <Value value={w.value} selected={selected} onSelect={onSelect} />
            {w.acceptable && <span className="pref"> +</span>}
            {cycle && <span className="muted"> (cycle)</span>}
            {sup?.support && (
              <a
                className={`support support-${sup.support.toLowerCase()}`}
                title={sup.rule ? `${sup.support}-support from ${sup.rule}` : `${sup.support}-support`}
                {...act(() => sup.rule && onRule?.(sup.rule))}
              >
                {sup.support.toLowerCase()}
              </a>
            )}
            <span className="timetag">{w.timetag}</span>
            {isOpen && (
              <ul role="group">
                <WmChildren
                  index={index}
                  id={w.value}
                  path={[...path, w.value]}
                  isOpen={rowOpen}
                  toggle={toggle}
                  filter={filter}
                  hitTags={hitTags}
                  selected={selected}
                  onSelect={onSelect}
                  root={w.value}
                />
              </ul>
            )}
          </li>
        );
      })}
    </>
  );
}

const GRAPH_LEVELS = 2;
const GRAPH_COLUMN = 190;
const GRAPH_MAX_NODES = 60;
const GRAPH_MAX_PARENTS = 20;

/**
 * The structure around an identifier as nodes and arrows: what points to it
 * on the left (the way back up), and a few levels of what it holds.
 */
export function WmGraph({
  index,
  root,
  selected,
  onSelect,
}: {
  index: WmIndex;
  root: string;
  selected?: string;
  onSelect: Select;
}) {
  // A node far down or to the right may have been clicked: show the new root,
  // its parents and Back again.
  const svg = useRef<SVGSVGElement>(null);
  useLayoutEffect(() => {
    const panel = svg.current?.closest(".right");
    if (panel) panel.scrollTop = panel.scrollLeft = 0;
  }, [root]);
  const { nodes, edges, moreParents, width, height } = useMemo(() => {
    const parents = index.parents(root);
    const shown = parents.slice(0, GRAPH_MAX_PARENTS);
    const left = shown.length > 0 ? 10 + GRAPH_COLUMN : 10;
    const level = new Map<string, number>([[root, 0]]);
    const columns: string[][] = [[root]];
    const edges: { from: string; to: string; attr: string; added: boolean; key: string }[] = [];
    let constants = 0;
    for (let l = 0; l < GRAPH_LEVELS; l++) {
      for (const id of columns[l] ?? []) {
        for (const w of index.children(id)) {
          if (w.acceptable) continue;
          if (level.size >= GRAPH_MAX_NODES) break;
          let to = w.value;
          if (!isIdentifier(w.value)) to = `#${constants++}:${w.value}`;
          if (!level.has(to)) {
            level.set(to, l + 1);
            (columns[l + 1] ??= []).push(to);
          }
          edges.push({ from: id, to, attr: w.attr, added: index.added.has(w.timetag), key: String(w.timetag) });
        }
      }
    }
    const pos = new Map<string, { x: number; y: number }>();
    columns.forEach((col, c) => col.forEach((id, r) => pos.set(id, { x: left + c * GRAPH_COLUMN, y: 16 + r * 26 })));
    const nodes = [...pos.entries()].map(([key, p]) => ({
      key,
      label: key.startsWith("#") ? key.slice(key.indexOf(":") + 1) : key,
      isId: !key.startsWith("#"),
      parent: false,
      ...p,
    }));
    // A parent may also be among the nodes below the root; it is drawn in both places.
    const up = shown.map((p, r) => ({
      key: `up:${p.id}`,
      label: p.id,
      isId: true,
      parent: true,
      x: 10,
      y: 16 + r * 26,
      attrs: p.wmes.map((w) => `^${w.attr}`).join(" "),
      added: p.wmes.some((w) => index.added.has(w.timetag)),
    }));
    return {
      nodes: [...up, ...nodes],
      edges: [
        ...up.map((p) => ({ key: p.key, label: p.attrs, added: p.added, a: p, b: pos.get(root)! })),
        ...edges.map((e) => ({
          key: e.key,
          label: `^${e.attr}`,
          added: e.added,
          a: pos.get(e.from)!,
          b: pos.get(e.to)!,
        })),
      ],
      moreParents: parents.length - shown.length,
      width: left + columns.length * GRAPH_COLUMN,
      height: 20 + Math.max(up.length + (parents.length > shown.length ? 1 : 0), ...columns.map((c) => c.length)) * 26,
    };
  }, [index, root]);
  return (
    <svg ref={svg} className="wm-graph" width={width} height={height} role="img" aria-label={`Graph of ${root}`}>
      {edges.map((e) => (
        <g key={e.key} className={e.added ? "edge added" : "edge"}>
          <line x1={e.a.x + 50} y1={e.a.y} x2={e.b.x} y2={e.b.y} />
          {/* Near its target: the labels of one node's many arrows then stand a row apart, not in a pile. */}
          <text
            x={e.a.x + 50 + (e.b.x - e.a.x - 50) * 0.86}
            y={e.a.y + (e.b.y - e.a.y) * 0.86 - 3}
            textAnchor="end"
          >
            {e.label}
          </text>
        </g>
      ))}
      {nodes.map((n) => (
        <g
          key={n.key}
          className={`node${n.isId ? " ident" : ""}${n.parent ? " parent" : ""}${n.key === selected ? " selected" : ""}`}
          onClick={() => n.isId && onSelect({ id: n.label })}
        >
          <rect x={n.x} y={n.y - 10} width={50} height={18} rx={4} />
          <text x={n.x + 4} y={n.y + 3}>
            {n.label.length > 7 ? `${n.label.slice(0, 6)}…` : n.label}
          </text>
          <title>{n.parent ? `${n.label}: go up to it` : n.label}</title>
        </g>
      ))}
      {moreParents > 0 && (
        <text className="more" x={10} y={19 + GRAPH_MAX_PARENTS * 26}>
          and {moreParents} more
        </text>
      )}
    </svg>
  );
}

function Preferences({
  client,
  threadId,
  index,
  selection,
  onSelect,
  onRule,
}: {
  client: CoreClient;
  threadId: number;
  index: WmIndex;
  selection: Selection;
  onSelect: Select;
  onRule: (rule: string) => void;
}) {
  const state =
    selection.prefState ??
    (selection.id ? index.stateOfOperator(selection.id) : undefined) ??
    (selection.id && index.view.stack.some((s) => s.id === selection.id) ? selection.id : undefined) ??
    index.bottomState() ??
    "S1";
  const goal = index.view.stack.find((s) => s.id === state);
  const [candidates, setCandidates] = useState<Candidate[]>([]);
  const [error, setError] = useState<string | null>(null);
  const pastView = index.view.lookingBack === true;
  useEffect(() => {
    let cancelled = false;
    if (pastView) return;
    client
      .request<{ candidates: Candidate[] }>("soar/preferences", { threadId, state })
      .then((r) => !cancelled && (setCandidates(r.candidates), setError(null)))
      .catch((e: unknown) => !cancelled && setError(String(e)));
    return () => {
      cancelled = true;
    };
  }, [client, threadId, state, index, pastView]);

  return (
    <div className="prefs">
      <p>
        Operator preferences in <IdLink id={state} selected={selection.id} onSelect={onSelect} />
        {goal?.operator ? (
          <>
            {" "}
            · selected {goal.operator.id} ({goal.operator.name})
          </>
        ) : (
          " · no operator selected"
        )}
        {index.view.stack.find((s) => s.depth === (goal?.depth ?? 0) + 1)?.impasse && (
          <span className="impasse">
            {" "}
            · {index.view.stack.find((s) => s.depth === (goal?.depth ?? 0) + 1)!.impasse}
          </span>
        )}
      </p>
      {pastView && (
        <p className="muted">
          Preferences are read from the kernel, so they show only for the decision the agent is at now.
        </p>
      )}
      {error && !pastView && <p className="error">{error}</p>}
      {candidates.length === 0 && !error && !pastView && <p className="muted">No operator preferences.</p>}
      <table>
        <thead>
          <tr>
            <th>Operator</th>
            <th>Preferences</th>
            <th>Chance</th>
          </tr>
        </thead>
        <tbody>
          {(pastView ? [] : candidates).map((c) => (
            <tr key={c.id} className={goal?.operator?.id === c.id ? "chosen" : undefined}>
              <td>
                <IdLink id={c.id} selected={selection.id} onSelect={onSelect} /> {c.name}
              </td>
              <td>
                <ul>
                  {c.preferences.map((p, i) => (
                    <li key={i} className={`pref-${p.kind.replace(/\s+/g, "-")}`}>
                      <span className="pref-kind">{p.kind}</span> {p.value}
                      {p.support && <span className="muted"> :{p.support}</span>}
                      {p.rule && (
                        <>
                          {" "}
                          <a className="rule" {...act(() => onRule(p.rule!))}>
                            <WrappingRuleName name={p.rule} />
                          </a>
                        </>
                      )}
                    </li>
                  ))}
                </ul>
              </td>
              <td>{c.probability !== undefined ? `${c.probability.toFixed(0)}%` : ""}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
