// Stage 5: the memories layout. Semantic memory (LTIs as a tree, a query
// box, the agent's ^smem links now), episodic memory (episodes by number,
// the cue and the retrieved episode side by side), RL values over
// decisions, chunk explanations, and statistics with saved run summaries.
// A module's tab appears only when the kernel has it. See docs/design,
// "Long-term memories, learning and statistics".

import { RuleName, act } from "./links";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import type { HistoryView } from "./history";
import {
  compareRuns,
  formatTime,
  ltiLinks,
  retrievedEpisode,
  rlLines,
  wmeLines,
  firingsLine,
  firingsPerStopLine,
  msPerDecisionLine,
  splitAtGaps,
  tokenCountLine,
  tokenLine,
  type ChunksReply,
  type EpmemReply,
  type Explanation,
  type MemNode,
  type MemoryLink,
  type ModuleName,
  type Modules,
  type Point,
  type RlReply,
  type RunSummary,
  type SmemReply,
} from "./memories";
import type { CoreClient } from "./protocol";
import { highlight } from "./soarText";

type Tab = "smem" | "epmem" | "rl" | "chunking" | "stats";

const TABS: { tab: Tab; label: string }[] = [
  { tab: "smem", label: "Semantic memory" },
  { tab: "epmem", label: "Episodic memory" },
  { tab: "rl", label: "Reinforcement learning" },
  { tab: "chunking", label: "Chunking" },
  { tab: "stats", label: "Statistics" },
];

const MODULE_NAMES: Record<ModuleName, string> = {
  smem: "Semantic memory",
  epmem: "Episodic memory",
  rl: "RL learning",
  chunking: "Chunking",
};

interface Props {
  client: CoreClient;
  threadId: number;
  /** Changes when the agent stops or runs a command. */
  version: number;
  onNotice: (text: string) => void;
  /** Opens a rule in the Rules layout. */
  onRule: (name: string) => void;
}

/** A rule's name that opens it in the Rules layout. */
export function RuleLink({ name, onRule }: { name: string; onRule: (name: string) => void }) {
  return (
    <a className="rule mono" {...act(() => onRule(name))} title={`${name}\nOpen this rule in the Rules layout`}>
      <RuleName name={name} />
    </a>
  );
}

/** Runs a request whenever its inputs change; `null` until it answers. */
function useRequest<T>(
  client: CoreClient,
  command: string | null,
  args: Record<string, unknown>,
  deps: unknown[],
): { data: T | null; error: string | null } {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!command) return;
    let cancelled = false;
    client
      .request<T>(command, args)
      .then((d) => !cancelled && (setData(d), setError(null)))
      .catch((e: unknown) => !cancelled && setError(String(e)));
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, command, ...deps]);
  return { data, error };
}

export function MemoriesView({ client, threadId, version, onNotice, onRule }: Props) {
  const [reload, setReload] = useState(0);
  const { data: modules, error } = useRequest<Modules>(client, "soar/modules", { threadId }, [threadId, version, reload]);
  const [tab, setTab] = useState<Tab>("stats");
  const shown = TABS.filter(({ tab: t }) => t === "stats" || modules?.[t].available);
  const current = shown.some((t) => t.tab === tab) ? tab : "stats";

  const toggle = (module: ModuleName, enabled: boolean) =>
    client
      .request("soar/setModule", { threadId, module, enabled })
      .then(() => setReload((n) => n + 1))
      .catch((e: unknown) => onNotice(String(e)));

  const off = (module: ModuleName) =>
    modules && !modules[module].enabled ? (
      <p className="module-off">
        {MODULE_NAMES[module]} is off.{" "}
        <button type="button" onClick={() => void toggle(module, true)}>
          Turn on
        </button>
      </p>
    ) : null;

  return (
    <div className="memories-layout">
      <nav className="memory-tabs" role="tablist" aria-label="Memories">
        {shown.map(({ tab: t, label }) => (
          <button key={t} type="button" role="tab" aria-selected={current === t} onClick={() => setTab(t)}>
            {label}
            {t !== "stats" && modules && !modules[t].enabled && <span className="muted"> (off)</span>}
          </button>
        ))}
        {error && <p className="error">{error}</p>}
        {modules && shown.length < TABS.length && (
          <p className="muted small">
            This kernel has no{" "}
            {TABS.filter((t) => !shown.includes(t))
              .map((t) => t.label.toLowerCase())
              .join(", ")}
            .
          </p>
        )}
      </nav>
      <section className="panel memory-panel" aria-label={TABS.find((t) => t.tab === current)?.label}>
        {current === "smem" && (
          <>
            {off("smem")}
            <SemanticMemory client={client} threadId={threadId} version={version} />
          </>
        )}
        {current === "epmem" && (
          <>
            {off("epmem")}
            <EpisodicMemory client={client} threadId={threadId} version={version} />
          </>
        )}
        {current === "rl" && (
          <>
            {off("rl")}
            <RlValues client={client} threadId={threadId} version={version} onRule={onRule} />
          </>
        )}
        {current === "chunking" && (
          <>
            {off("chunking")}
            <Chunking client={client} threadId={threadId} version={version} onNotice={onNotice} onRule={onRule} />
          </>
        )}
        {current === "stats" && (
          <Statistics client={client} threadId={threadId} version={version} onNotice={onNotice} onRule={onRule} />
        )}
      </section>
    </div>
  );
}

function Links({ links, title }: { links: MemoryLink[]; title: string }) {
  const used = links.filter((l) => l.command.length || l.result.length);
  return (
    <div className="memory-links">
      <h3>{title}</h3>
      {used.length === 0 && <p className="muted">No state has a command or result now.</p>}
      {used.map((l) => (
        <div key={l.link} className="memory-link">
          <span className="mono">
            {l.state} ^{l.link.startsWith("E") ? "epmem" : "smem"} {l.link}
          </span>
          <div className="link-parts">
            <div>
              <h4>Command</h4>
              <pre className="mono">{wmeLines(l.command).join("\n") || "—"}</pre>
            </div>
            <div>
              <h4>Result</h4>
              <pre className="mono">{wmeLines(l.result).join("\n") || "—"}</pre>
            </div>
          </div>
        </div>
      ))}
    </div>
  );
}

// ---- Semantic memory ----

function SemanticMemory({ client, threadId, version }: { client: CoreClient; threadId: number; version: number }) {
  const [cue, setCue] = useState("");
  const [query, setQuery] = useState<string | null>(null);
  const { data: all, error } = useRequest<SmemReply>(client, "soar/smem", { threadId }, [threadId, version]);
  const { data: found, error: queryError } = useRequest<SmemReply>(
    client,
    query === null ? null : "soar/smem",
    { threadId, query },
    [threadId, query, version],
  );
  const byId = useMemo(() => new Map((all?.nodes ?? []).map((n) => [n.id, n])), [all]);
  const roots = useMemo(() => {
    const nodes = all?.nodes ?? [];
    const pointedTo = new Set(nodes.flatMap(ltiLinks));
    const tops = nodes.filter((n) => !pointedTo.has(n.id));
    return tops.length ? tops : nodes;
  }, [all]);

  return (
    <div className="smem">
      <form
        className="query-box"
        onSubmit={(e) => {
          e.preventDefault();
          setQuery(cue.trim() || null);
        }}
      >
        <input aria-label="Semantic memory query" placeholder="(<a> ^name alpha)" value={cue} onChange={(e) => setCue(e.target.value)} />
        <button type="submit">Query</button>
        {query !== null && (
          <button type="button" onClick={() => (setQuery(null), setCue(""))}>
            Clear
          </button>
        )}
      </form>
      {queryError && <p className="error">{queryError}</p>}
      {query !== null && found && (
        <div className="query-result">
          <h3>Retrieved by {query}</h3>
          {found.nodes.length === 0 && <p className="muted">{found.messages.join(" ") || "Nothing matched."}</p>}
          {found.nodes.map((n) => (
            <LtiTree key={n.id} node={n} byId={byId} depth={0} seen={[]} />
          ))}
        </div>
      )}
      {all && <Links links={all.links} title="The agent's ^smem links now" />}
      <h3>
        Long-term identifiers{" "}
        <span className="muted">
          {all ? `${all.total}${all.total > all.nodes.length ? `, first ${all.nodes.length} shown` : ""}` : ""}
        </span>
      </h3>
      {error && <p className="error">{error}</p>}
      {all && all.total === 0 && <p className="muted">{all.messages.join(" ") || "Semantic memory is empty."}</p>}
      <div className="lti-tree" role="tree" aria-label="Long-term identifiers">
        {roots.map((n) => (
          <LtiTree key={n.id} node={n} byId={byId} depth={0} seen={[]} />
        ))}
      </div>
    </div>
  );
}

function LtiTree({ node, byId, depth, seen }: { node: MemNode; byId: Map<string, MemNode>; depth: number; seen: string[] }) {
  const [open, setOpen] = useState(false);
  const children = ltiLinks(node).filter((id) => byId.has(id) && !seen.includes(id));
  return (
    <div className="lti" role="treeitem" aria-expanded={children.length ? open : undefined}>
      <div className="lti-row mono" style={{ paddingLeft: depth * 16 }}>
        {children.length > 0 ? (
          <button type="button" className="twisty" aria-label={open ? "Fold" : "Unfold"} onClick={() => setOpen(!open)}>
            {open ? "▾" : "▸"}
          </button>
        ) : (
          <span className="twisty" />
        )}
        <span className="id">{node.id}</span>
        {node.wmes.map(([a, v], i) => (
          <span key={i}>
            {" "}
            <span className="attr">^{a}</span> <span className={v.startsWith("@") ? "id" : "value"}>{v}</span>
          </span>
        ))}
        {node.activation !== undefined && <span className="muted"> [{node.activation.toFixed(3)}]</span>}
      </div>
      {open &&
        children.map((id) => {
          const child = byId.get(id);
          return child ? <LtiTree key={id} node={child} byId={byId} depth={depth + 1} seen={[...seen, node.id]} /> : null;
        })}
    </div>
  );
}

// ---- Episodic memory ----

function EpisodicMemory({ client, threadId, version }: { client: CoreClient; threadId: number; version: number }) {
  const [episode, setEpisode] = useState<number | null>(null);
  const { data, error } = useRequest<EpmemReply>(client, "soar/epmem", episode === null ? { threadId } : { threadId, episode }, [
    threadId,
    version,
    episode,
  ]);
  const count = data?.episodes ?? 0;
  const retrieved = data?.links.map(retrievedEpisode).find((n) => n !== null) ?? null;

  return (
    <div className="epmem">
      <div className="episode-bar">
        <span>
          {count} episode{count === 1 ? "" : "s"}
        </span>
        <button type="button" disabled={!episode || episode <= 1} onClick={() => setEpisode((e) => Math.max(1, (e ?? 2) - 1))}>
          ‹
        </button>
        <input
          type="number"
          aria-label="Episode"
          min={1}
          max={Math.max(1, count)}
          value={episode ?? ""}
          placeholder="#"
          onChange={(e) => setEpisode(e.target.value ? Math.max(1, Number(e.target.value)) : null)}
        />
        <button type="button" disabled={!count || (episode ?? 0) >= count} onClick={() => setEpisode((e) => Math.min(count, (e ?? 0) + 1))}>
          ›
        </button>
        <button type="button" disabled={!count} onClick={() => setEpisode(count)}>
          Latest
        </button>
        {retrieved !== null && (
          <button type="button" onClick={() => setEpisode(retrieved)}>
            Show retrieved episode {retrieved}
          </button>
        )}
      </div>
      {error && <p className="error">{error}</p>}
      <div className="cue-and-episode">
        <div>{data && <Links links={data.links} title="Cue and result now" />}</div>
        <div>
          <h3>{episode ? `Episode ${episode}` : "Choose an episode"}</h3>
          {data?.nodes && (
            <pre className="mono episode">
              {data.nodes.map((n) => `(${n.id} ${n.wmes.map(([a, v]) => `^${a} ${v}`).join(" ")})`).join("\n")}
            </pre>
          )}
        </div>
      </div>
    </div>
  );
}

// ---- RL ----

const PALETTE = ["#0969da", "#cf222e", "#1a7f37", "#8250df", "#bc4c00", "#0598bc", "#bf3989", "#6e7781"];

interface ChartLine {
  name: string;
  points: Point[];
  /** Drawn against its own scale, shown on the right. */
  right?: boolean;
  /** Stretches of decisions, as [first, last], the line does not cross. */
  gaps?: [number, number][];
}

function LineChart({ lines, label, height = 180, legend }: { lines: ChartLine[]; label: string; height?: number; legend?: boolean }) {
  const w = 640;
  const h = height;
  const all = lines.flatMap((l) => l.points);
  if (all.length === 0) return <p className="muted">Nothing to plot yet.</p>;
  const hasRight = lines.some((l) => l.right && l.points.length > 0);
  const xr = hasRight ? w - 50 : w - 10;
  const x0 = Math.min(...all.map((p) => p.x));
  const x1 = Math.max(...all.map((p) => p.x), x0 + 1);
  const scale = (pts: Point[]) => {
    const lo = Math.min(0, ...pts.map((p) => p.y));
    const hi = Math.max(...pts.map((p) => p.y), lo + 1e-9);
    return { lo, hi, y: (v: number) => h - 4 - ((v - lo) / (hi - lo)) * (h - 14) };
  };
  const leftPts = lines.filter((l) => !l.right).flatMap((l) => l.points);
  const left = scale(leftPts.length ? leftPts : all);
  const right = scale(lines.filter((l) => l.right).flatMap((l) => l.points));
  const x = (v: number) => 40 + ((v - x0) / (x1 - x0)) * (xr - 40);
  return (
    <>
      <svg className="line-chart" viewBox={`0 0 ${w} ${h + 18}`} role="img" aria-label={label}>
        <line x1={40} x2={xr} y1={left.y(left.lo)} y2={left.y(left.lo)} className="axis" />
        <line x1={40} x2={40} y1={4} y2={h - 4} className="axis" />
        <text x={36} y={left.y(left.hi) + 4} className="tick" textAnchor="end" fill={hasRight ? PALETTE[0] : undefined}>
          {+left.hi.toPrecision(3)}
        </text>
        <text x={36} y={left.y(left.lo)} className="tick" textAnchor="end">
          {+left.lo.toPrecision(3)}
        </text>
        {hasRight && (
          <>
            <line x1={xr} x2={xr} y1={4} y2={h - 4} className="axis" />
            <text x={xr + 4} y={right.y(right.hi) + 4} className="tick" fill={PALETTE[1]}>
              {+right.hi.toPrecision(3)}
            </text>
            <text x={xr + 4} y={right.y(right.lo)} className="tick">
              {+right.lo.toPrecision(3)}
            </text>
          </>
        )}
        <text x={40} y={h + 14} className="tick">
          {x0}
        </text>
        <text x={xr} y={h + 14} className="tick" textAnchor="end">
          decision {x1}
        </text>
        {lines.map((l, i) => {
          const y = l.right ? right.y : left.y;
          const color = PALETTE[i % PALETTE.length];
          return (
            <g key={l.name}>
              {splitAtGaps(l.points, l.gaps ?? []).map((part) => (
                <polyline
                  key={part[0]!.x}
                  fill="none"
                  stroke={color}
                  strokeWidth={1.5}
                  strokeLinecap="round"
                  points={(part.length > 1 ? part : [part[0]!, part[0]!]).map((p) => `${x(p.x)},${y(p.y)}`).join(" ")}
                >
                  <title>{l.name}</title>
                </polyline>
              ))}
              {l.points.length < 60 &&
                l.points.map((p, j) => (
                  <circle key={j} cx={x(p.x)} cy={y(p.y)} r={2.5} fill={color}>
                    <title>{`${l.name}: ${+p.y.toPrecision(4)} at decision ${p.x}`}</title>
                  </circle>
                ))}
            </g>
          );
        })}
      </svg>
      {legend && (
        <p className="chart-legend small">
          {lines.map((l, i) => l.points.length > 0 && (
            <span key={l.name}>
              <span className="swatch" style={{ background: PALETTE[i % PALETTE.length] }} /> {l.name}
              {hasRight && (l.right ? " (right scale)" : " (left scale)")}
            </span>
          ))}
        </p>
      )}
    </>
  );
}

function RlValues({
  client,
  threadId,
  version,
  onRule,
}: {
  client: CoreClient;
  threadId: number;
  version: number;
  onRule: (name: string) => void;
}) {
  const { data, error } = useRequest<RlReply>(client, "soar/rl", { threadId }, [threadId, version]);
  const lines = useMemo(() => rlLines(data?.series ?? []), [data]);
  const [shown, setShown] = useState<string[] | null>(null);
  const visible = shown ?? lines.slice(0, PALETTE.length).map((l) => l.name);
  if (error) return <p className="error">{error}</p>;
  if (!data) return <p className="muted">Reading RL values…</p>;
  return (
    <div className="rl">
      <p className="muted small">Values are sampled each time the agent stops, from when the Memories layout was first opened in this session.
        Earlier changes are not in the chart.</p>
      <LineChart lines={lines.filter((l) => visible.includes(l.name))} label="RL values over decisions" />
      <table className="data-table">
        <thead>
          <tr>
            <th />
            <th>RL rule</th>
            <th className="num">Value</th>
            <th className="num">Updates</th>
          </tr>
        </thead>
        <tbody>
          {data.values.length === 0 && (
            <tr>
              <td colSpan={4} className="muted">
                The agent has no RL rules.
              </td>
            </tr>
          )}
          {data.values.map((v) => {
            const i = lines.findIndex((l) => l.name === v.rule);
            const on = visible.includes(v.rule);
            return (
              <tr key={v.rule}>
                <td>
                  <input
                    type="checkbox"
                    aria-label={`Plot ${v.rule}`}
                    checked={on}
                    onChange={() => setShown(on ? visible.filter((n) => n !== v.rule) : [...visible, v.rule])}
                  />
                  {on && i >= 0 && <span className="swatch" style={{ background: PALETTE[i % PALETTE.length] }} />}
                </td>
                <td>
                  <RuleLink name={v.rule} onRule={onRule} />
                </td>
                <td className="num">{v.value.toFixed(4)}</td>
                <td className="num">{v.updates}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

// ---- Chunking ----

function Chunking({
  client,
  threadId,
  version,
  onNotice,
  onRule,
}: {
  client: CoreClient;
  threadId: number;
  version: number;
  onNotice: (t: string) => void;
  onRule: (name: string) => void;
}) {
  const [reload, setReload] = useState(0);
  const { data, error } = useRequest<ChunksReply>(client, "soar/chunks", { threadId }, [threadId, version, reload]);
  const [selected, setSelected] = useState<string | null>(null);
  const { data: ex, error: exError } = useRequest<Explanation>(
    client,
    selected ? "soar/explain" : null,
    { threadId, name: selected },
    [threadId, selected, version],
  );
  const canExplain = data?.explain !== false;
  const setAll = (enabled: boolean) =>
    client
      .request("soar/setExplainAll", { threadId, enabled })
      .then(() => setReload((n) => n + 1))
      .catch((e: unknown) => onNotice(String(e)));

  return (
    <div className="chunking">
      <div className="chunk-list">
        {canExplain ? (
          <label className="check">
            <input type="checkbox" checked={data?.explainAll ?? false} onChange={(e) => void setAll(e.target.checked)} />
            Record explanations of new chunks
          </label>
        ) : (
          <p className="muted small">This kernel does not explain chunks; choosing a chunk shows its rule.</p>
        )}
        {error && <p className="error">{error}</p>}
        <h3>
          Chunks learned <span className="muted">{data?.learned.length ?? ""}</span>
        </h3>
        {data?.learned.length === 0 && <p className="muted">No chunks yet.</p>}
        <ul className="plain" role="listbox" aria-label="Chunks">
          {data?.learned.map((c) => (
            <li key={c} role="option" aria-selected={c === selected}>
              <button type="button" className={`link mono ${c === selected ? "current" : ""}`} onClick={() => setSelected(c)}>
                {c}
              </button>
              {canExplain && !data.explained.includes(c) && <span className="muted" title="Learned while explanations were not recorded"> ·</span>}
            </li>
          ))}
        </ul>
      </div>
      <div className="explanation">
        {!selected && <p className="muted">Choose a chunk to see how it was learned.</p>}
        {exError && <p className="error">{exError}</p>}
        {ex && ex.name === selected && (
          <>
            <h3>
              <RuleLink name={ex.name} onRule={onRule} />
            </h3>
            <pre className="soar-code">
              {highlight(ex.rule, null).map((sp, i) => (
                <span key={i} className={sp.cls}>
                  {sp.text}
                </span>
              ))}
            </pre>
            {canExplain && !ex.explained && (
              <p className="module-off">
                No explanation was recorded for this chunk. Turn on “Record explanations of new chunks” before the agent learns it.
              </p>
            )}
            {ex.sections.map((s) => (
              <details key={s.title} open={s.title === "Formation"}>
                <summary>{s.title}</summary>
                <pre className="mono explain-text">{s.text}</pre>
              </details>
            ))}
          </>
        )}
      </div>
    </div>
  );
}

// ---- Statistics ----

function Card({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="stat-card">
      <div className="stat-value">{children}</div>
      <div className="stat-label">{label}</div>
    </div>
  );
}

function Bars({
  rows,
  label,
  unit = "",
  onName,
}: {
  rows: [string, number][];
  label: string;
  unit?: string;
  /** Makes each name a link. */
  onName?: (name: string) => void;
}) {
  const most = Math.max(1e-9, ...rows.map((r) => r[1]));
  return (
    <table className="bars" aria-label={label}>
      <tbody>
        {rows.map(([name, n]) => (
          <tr key={name}>
            <td className="mono bar-name" title={name}>
              {onName ? <RuleLink name={name} onRule={onName} /> : name}
            </td>
            <td className="bar-cell">
              <span className="bar-fill" style={{ width: `${(n / most) * 100}%` }} />
            </td>
            <td className="num">
              {n}
              {unit}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Statistics({
  client,
  threadId,
  version,
  onNotice,
  onRule,
}: {
  client: CoreClient;
  threadId: number;
  version: number;
  onNotice: (t: string) => void;
  onRule: (name: string) => void;
}) {
  const [saved, setSaved] = useState(0);
  const { data, error } = useRequest<RunSummary>(client, "soar/stats", { threadId }, [threadId, version, saved]);
  const { data: history } = useRequest<HistoryView>(client, "soar/history", { threadId }, [threadId, version]);
  const { data: runs } = useRequest<{ directory: string; summaries: { path: string; summary: RunSummary }[] }>(
    client,
    "soar/runSummaries",
    {},
    [saved],
  );
  const [label, setLabel] = useState("");
  const [picked, setPicked] = useState<string[]>([]);
  const series = useMemo(() => data?.series ?? [], [data]);
  const msLine = useMemo(() => msPerDecisionLine(series), [series]);
  // Rete tokens at every decision where the kernel counts them (Soar-Rust);
  // otherwise CSoar's token memory at each stop.
  const counts = useMemo(() => tokenCountLine(data?.tokens ?? []), [data]);
  const memory = useMemo(() => tokenLine(series), [series]);
  const tokens = counts.length ? counts : memory;
  const tokenName = counts.length ? "Rete tokens" : "Token memory (KB)";
  // Firings per decision from the history where it was recorded, which
  // has every decision; otherwise between stops.
  const fired = useMemo(() => {
    const recorded = firingsLine(history?.records ?? []);
    return recorded.length > 1 ? recorded : firingsPerStopLine(series);
  }, [history, series]);

  if (error) return <p className="error">{error}</p>;
  if (!data) return <p className="muted">Reading statistics…</p>;
  const s = data.stats;
  const perDecision = s.decisions ? ((s.kernelTime * 1000) / s.decisions).toFixed(3) : "—";
  const phases: [string, number][] = (["input", "propose", "decide", "apply", "output"] as const).map((k) => [k, s.phases[k]]);
  const chosen = (runs?.summaries ?? []).filter((r) => picked.includes(r.path)).map((r) => r.summary);
  const comparison = compareRuns([...chosen, { ...data, label: "now" }]);

  const save = () =>
    client
      .request<{ path: string }>("soar/saveRunSummary", { threadId, label })
      .then((r) => (onNotice(`Run summary saved to ${r.path}`), setSaved((n) => n + 1), setLabel("")))
      .catch((e: unknown) => onNotice(String(e)));

  return (
    <div className="stats">
      <div className="stat-cards">
        <Card label="Decisions">{s.decisions}</Card>
        <Card label="Rule firings">{s.firings}</Card>
        <Card label="Elaboration cycles">{s.elaborations}</Card>
        <Card label="WME changes">{s.wmeChanges}</Card>
        <Card label="WM size now / mean / max">
          {s.wmCurrent} / {Math.round(s.wmMean)} / {s.wmMax}
        </Card>
        <Card label="Kernel time">{s.kernelTime.toFixed(3)} s</Card>
        <Card label="msec per decision">{perDecision}</Card>
        <Card label="Last run">
          <span title={data.reason}>{data.outcome}</span>
        </Card>
      </div>
      <div className="stat-grid">
        <div>
          <h3>Time per phase (s)</h3>
          <Bars rows={phases} label="Time per phase" />
          <h3>Msec per decision</h3>
          {msLine.length ? (
            <LineChart lines={[{ name: "Kernel msec per decision", points: msLine }]} label="Msec per decision" height={120} />
          ) : (
            <p className="muted">Kernel time per decision between stops; run or step the agent to see it.</p>
          )}
          <h3>Rule firings and tokens</h3>
          {fired.length || tokens.length ? (
            <LineChart
              lines={[
                { name: "Rule firings per decision", points: fired },
                { name: tokenName, points: tokens, right: true, gaps: counts.length ? data.tokenGaps : undefined },
              ]}
              label="Rule firings per decision and tokens"
              height={120}
              legend
            />
          ) : (
            <p className="muted">Firings per decision and the rete's tokens; run or step the agent to see them.</p>
          )}
          {series.length > 0 && tokens.length === 0 && !data.tokens && (
            <p className="muted small">This kernel does not report its tokens.</p>
          )}
          {data.tokens && (history?.fast || (data.tokenGaps?.length ?? 0) > 0) && (
            <p className="muted small">Rete tokens are not counted during Fast Execution.</p>
          )}
        </div>
        <div>
          <h3>
            Firings per rule{" "}
            <span className="muted">{data.topRules.length > 20 ? `(most fired 20 of ${data.topRules.length})` : ""}</span>
          </h3>
          <Bars rows={data.topRules.slice(0, 20)} label="Firings per rule" onName={onRule} />
        </div>
      </div>
      <h3>Run summaries</h3>
      <form
        className="query-box"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <input aria-label="Run label" placeholder="Label, such as a library version" value={label} onChange={(e) => setLabel(e.target.value)} />
        <button type="submit">Save run summary</button>
        {runs && <span className="muted small">{runs.directory}</span>}
      </form>
      {runs && runs.summaries.length > 0 && (
        <>
          <table className="data-table runs">
            <thead>
              <tr>
                <th />
                <th>Saved</th>
                <th>Agent</th>
                <th>Label</th>
                <th>Outcome</th>
                <th className="num">Decisions</th>
                <th className="num">Firings</th>
                <th className="num">Kernel s</th>
              </tr>
            </thead>
            <tbody>
              {[...runs.summaries].reverse().map(({ path, summary: r }) => (
                <tr key={path}>
                  <td>
                    <input
                      type="checkbox"
                      aria-label={`Compare ${r.label || formatTime(r.savedAt)}`}
                      checked={picked.includes(path)}
                      onChange={() => setPicked((p) => (p.includes(path) ? p.filter((x) => x !== path) : [...p, path]))}
                    />
                  </td>
                  <td>{formatTime(r.savedAt)}</td>
                  <td className="mono">{r.agent}</td>
                  <td>{r.label}</td>
                  <td>{r.outcome}</td>
                  <td className="num">{r.stats.decisions}</td>
                  <td className="num">{r.stats.firings}</td>
                  <td className="num">{r.stats.kernelTime.toFixed(3)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {chosen.length > 0 && (
            <table className="data-table compare" aria-label="Compare runs">
              <thead>
                <tr>
                  <th />
                  {chosen.map((r, i) => (
                    <th key={i} className="num">
                      {r.label || formatTime(r.savedAt)}
                    </th>
                  ))}
                  <th className="num">Now</th>
                </tr>
              </thead>
              <tbody>
                {comparison.map((row) => (
                  <tr key={row.label} className={row.differs ? "differs" : ""}>
                    <td>{row.label}</td>
                    {row.values.map((v, i) => (
                      <td key={i} className="num">
                        {v}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </>
      )}
    </div>
  );
}
