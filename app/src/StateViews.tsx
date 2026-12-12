// Stage 2 views: goal stack, task panel and the inspector (working memory
// as a tree or graph, and operator preferences). They all follow one
// selection, shared with the trace.

import { useEffect, useMemo, useState } from "react";
import { pickPath } from "./files";
import type { CoreClient } from "./protocol";
import { RuleMatches } from "./RuleMatches";
import {
  isIdentifier,
  matchPattern,
  parsePattern,
  type Candidate,
  type PatternHit,
  type Selection,
  type TaskSection,
  type Wme,
  type WmeSupport,
  type WmIndex,
} from "./state";

type Select = (s: Selection) => void;

function IdLink({ id, selected, onSelect }: { id: string; selected?: string; onSelect: Select }) {
  return (
    <a className={`id${id === selected ? " selected" : ""}`} onClick={() => onSelect({ id })}>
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

export function GoalStack({
  index,
  selection,
  onSelect,
  onLocate,
}: {
  index: WmIndex | null;
  selection: Selection;
  onSelect: Select;
  /** Shows a trace line. */
  onLocate: (traceIndex: number) => void;
}) {
  return (
    <section className="panel goal-stack" aria-label="Goal stack">
      <h2>Goal stack</h2>
      {!index ? (
        <p className="muted">Stopped agents show their states here.</p>
      ) : (
        <ol>
          {index.view.stack.map((s) => (
            <li
              key={s.id}
              className={selection.id === s.id ? "current" : undefined}
              style={{ paddingLeft: (s.depth - 1) * 12 }}
            >
              <IdLink id={s.id} selected={selection.id} onSelect={onSelect} />
              {s.impasse && <span className="impasse"> {s.impasse}</span>}
              {s.startDecision !== undefined && (
                <a
                  className="decision-link"
                  title="Show where the state started in the trace"
                  onClick={() => s.traceIndex !== undefined && onLocate(s.traceIndex)}
                >
                  {" "}
                  @{s.startDecision}
                </a>
              )}
              {s.operator && (
                <div className="operator" style={{ paddingLeft: 12 }}>
                  O:{" "}
                  <a
                    className={`id${selection.id === s.operator.id ? " selected" : ""}`}
                    title="Show its preferences"
                    onClick={() => onSelect({ id: s.operator!.id, prefState: s.id })}
                  >
                    {s.operator.id}
                  </a>{" "}
                  ({s.operator.name})
                </div>
              )}
              {!s.operator && (
                <div className="operator muted" style={{ paddingLeft: 12 }}>
                  <a onClick={() => onSelect({ prefState: s.id, id: selection.id })}>no operator</a>
                </div>
              )}
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}

// ---- Task panel ----

export function TaskPanel({
  client,
  threadId,
  index,
  decision,
  selection,
  onSelect,
}: {
  client: CoreClient;
  threadId: number;
  index: WmIndex | null;
  /** An earlier decision to show, when looking back. */
  decision?: number;
  selection: Selection;
  onSelect: Select;
}) {
  const [sections, setSections] = useState<TaskSection[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [path, setPath] = useState("");
  const [configVersion, setConfigVersion] = useState(0);

  useEffect(() => {
    if (!index) return;
    let cancelled = false;
    client
      .request<{ sections: TaskSection[] }>(
        "soar/taskPanel",
        decision === undefined ? { threadId } : { threadId, decision },
      )
      .then((r) => !cancelled && (setSections(r.sections), setError(null)))
      .catch((e: unknown) => !cancelled && setError(String(e)));
    return () => {
      cancelled = true;
    };
  }, [client, threadId, index, configVersion, decision]);

  const load = (p: string | null) => {
    client
      .request("soar/setTaskPanelConfig", p ? { path: p } : {})
      .then(() => setConfigVersion((v) => v + 1))
      .catch((e: unknown) => setError(String(e)));
  };

  const shown = sections.filter((s) => s.items.length > 0);
  return (
    <section className="panel task-panel" aria-label="Task panel">
      <h2>Task panel</h2>
      {shown.length === 0 && <p className="muted">Nothing the conventions name is in working memory.</p>}
      {shown.map((s) => (
        <div key={s.label} className="task-section">
          <h3>{s.label}</h3>
          <ul>
            {s.items.map((item, i) => (
              <li key={i}>
                <span className="muted">{item.state}</span>{" "}
                <Value value={item.value} selected={selection.id} onSelect={onSelect} />
                {item.marks.map((m) => (
                  <span key={m} className={`mark mark-${m}`}>
                    {m}
                  </span>
                ))}
                {item.summary && <div className="summary">{item.summary}</div>}
              </li>
            ))}
          </ul>
        </div>
      ))}
      <details className="task-config">
        <summary>Conventions file</summary>
        <input
          aria-label="Conventions file path"
          placeholder="/path/to/task-panel.json"
          value={path}
          onChange={(e) => setPath(e.target.value)}
        />
        <button
          type="button"
          onClick={() =>
            void pickPath("json", "Choose a task panel conventions file").then((p) => {
              if (p) {
                setPath(p);
                load(p);
              }
            })
          }
        >
          Browse…
        </button>
        <button type="button" onClick={() => load(path.trim() || null)}>
          Load
        </button>
        <button type="button" onClick={() => load(null)}>
          Default
        </button>
      </details>
      {error && <p className="error">{error}</p>}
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
}) {
  const [tab, setTab] = useState<Tab>("wm");
  // Picking a rule in the Rule matches tab opens it.
  const [seenRule, setSeenRule] = useState(matchRule?.n);
  if (matchRule?.n !== seenRule) {
    setSeenRule(matchRule?.n);
    if (matchRule) setTab("matches");
  }
  // Clicking an operator in the goal stack opens its preferences.
  const [seenPref, setSeenPref] = useState(selection.prefState);
  if (selection.prefState !== seenPref) {
    setSeenPref(selection.prefState);
    if (selection.prefState) setTab("prefs");
  }

  return (
    <section className="panel inspector" aria-label="Inspector">
      <div className="tabs" role="tablist">
        <button type="button" role="tab" aria-selected={tab === "wm"} onClick={() => setTab("wm")}>
          Working memory
        </button>
        <button type="button" role="tab" aria-selected={tab === "prefs"} onClick={() => setTab("prefs")}>
          Preferences
        </button>
        <button type="button" role="tab" aria-selected={tab === "matches"} onClick={() => setTab("matches")}>
          Rule matches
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
      ) : tab === "wm" ? (
        <WorkingMemory
          client={client}
          threadId={threadId}
          index={index}
          selection={selection}
          onSelect={onSelect}
          onRule={onRule}
        />
      ) : (
        <Preferences
          client={client}
          threadId={threadId}
          index={index}
          selection={selection}
          onSelect={onSelect}
          onRule={onRule}
        />
      )}
    </section>
  );
}

function WorkingMemory({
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
  const root = selection.id && index.has(selection.id) ? selection.id : (index.bottomState() ?? "S1");
  const [graph, setGraph] = useState(false);
  const [pins, setPins] = useState<string[]>([]);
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
        <span>
          Root <IdLink id={root} selected={selection.id} onSelect={onSelect} />
        </span>
        <button type="button" aria-pressed={graph} onClick={() => setGraph((g) => !g)}>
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
              <button type="button" aria-label={`Unpin ${p}`} onClick={() => setPins((ps) => ps.filter((x) => x !== p))}>
                ×
              </button>
            </div>
            {index.has(p) ? (
              <WmTree index={index} root={p} filter={filter} hitTags={hitTags} selected={selection.id} onSelect={onSelect} />
            ) : (
              <p className="muted">Not in working memory now.</p>
            )}
          </div>
        ))}
      {graph ? (
        <WmGraph index={index} root={root} selected={selection.id} onSelect={onSelect} />
      ) : (
        <WmTree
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

/** An identifier's WMEs as an expandable tree; cycles show as links. */
export function WmTree(props: TreeProps) {
  const [open, setOpen] = useState<Set<string>>(new Set());
  const toggle = (key: string) =>
    setOpen((o) => {
      const next = new Set(o);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  return (
    <ul className="wm-tree" role="tree">
      <WmChildren {...props} id={props.root} path={[props.root]} open={open} toggle={toggle} />
    </ul>
  );
}

function WmChildren({
  index,
  id,
  path,
  open,
  toggle,
  filter,
  hitTags,
  selected,
  onSelect,
  support,
  onRule,
}: TreeProps & { id: string; path: string[]; open: Set<string>; toggle: (k: string) => void }) {
  const f = filter.trim().replace(/^\^/, "");
  const keep = (w: Wme) => !f || w.attr.includes(f);
  const rows: { w: Wme; removed: boolean }[] = [
    ...index.children(id).filter(keep).map((w) => ({ w, removed: false })),
    ...index.removed(id).filter(keep).map((w) => ({ w, removed: true })),
  ];
  return (
    <>
      {rows.map(({ w, removed }) => {
        const key = `${path.join(".")}|${w.timetag}`;
        const expandable = !removed && !w.acceptable && index.has(w.value);
        const cycle = path.includes(w.value);
        const isOpen = expandable && !cycle && open.has(key);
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
              <button type="button" className="fold" onClick={() => toggle(key)} aria-label={isOpen ? "Collapse" : "Expand"}>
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
                onClick={() => sup.rule && onRule?.(sup.rule)}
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
                  open={open}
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
const GRAPH_MAX_NODES = 60;

/** The structure around an identifier as nodes and arrows, a few levels deep. */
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
  const { nodes, edges, width, height } = useMemo(() => {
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
    columns.forEach((col, c) => col.forEach((id, r) => pos.set(id, { x: 10 + c * 190, y: 16 + r * 26 })));
    const nodes = [...pos.entries()].map(([key, p]) => ({
      key,
      label: key.startsWith("#") ? key.slice(key.indexOf(":") + 1) : key,
      isId: !key.startsWith("#"),
      ...p,
    }));
    return {
      nodes,
      edges: edges.map((e) => ({ ...e, a: pos.get(e.from)!, b: pos.get(e.to)! })),
      width: 10 + columns.length * 190,
      height: 20 + Math.max(...columns.map((c) => c.length)) * 26,
    };
  }, [index, root]);
  return (
    <svg className="wm-graph" width={width} height={height} role="img" aria-label={`Graph of ${root}`}>
      {edges.map((e) => (
        <g key={e.key} className={e.added ? "edge added" : "edge"}>
          <line x1={e.a.x + 50} y1={e.a.y} x2={e.b.x} y2={e.b.y} />
          <text x={(e.a.x + 50 + e.b.x) / 2} y={(e.a.y + e.b.y) / 2 - 3}>
            ^{e.attr}
          </text>
        </g>
      ))}
      {nodes.map((n) => (
        <g
          key={n.key}
          className={`node${n.isId ? " ident" : ""}${n.key === selected ? " selected" : ""}`}
          onClick={() => n.isId && onSelect({ id: n.key })}
        >
          <rect x={n.x} y={n.y - 10} width={50} height={18} rx={4} />
          <text x={n.x + 4} y={n.y + 3}>
            {n.label.length > 7 ? `${n.label.slice(0, 6)}…` : n.label}
          </text>
          <title>{n.label}</title>
        </g>
      ))}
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
          <span className="impasse"> · {index.view.stack.find((s) => s.depth === (goal?.depth ?? 0) + 1)!.impasse}</span>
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
                          <a className="rule" onClick={() => onRule(p.rule!)}>
                            {p.rule}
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
