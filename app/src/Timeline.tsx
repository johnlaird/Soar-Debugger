import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CoreClient } from "./protocol";
import { spans, type DecisionRecord, type HistoryView } from "./history";
import { memoryKind } from "./memories";

/** Soar's decision cycle; propose and apply are elaboration phases. */
export const PHASES = [
  { key: "input", label: "Input", about: "the input link is updated" },
  {
    key: "propose",
    label: "Propose",
    about: "elaboration: rules propose operators and elaborate states, in waves until quiescence",
  },
  { key: "decide", label: "Decide", about: "an operator is selected, or an impasse makes a substate" },
  { key: "apply", label: "Apply", about: "elaboration: rules apply the selected operator, in waves until quiescence" },
  { key: "output", label: "Output", about: "commands on the output link go to the environment" },
] as const;

/**
 * Where the agent is in its decision cycle, like the Java debugger's phase
 * diagram: the five phases in order, joined by arrows, with a loop from
 * Output back to Input, and the one it runs next marked.
 */
export function PhaseStrip({ phase }: { phase?: string }) {
  const next = PHASES.find((p) => p.key === phase);
  return (
    <ol
      className="phase-strip"
      aria-label={next ? `Stopped before the ${next.label.toLowerCase()} phase` : "Decision-cycle phase"}
      title={
        next
          ? `Stopped before the ${next.label.toLowerCase()} phase: ${next.about}.`
          : "The kernel has not said which phase is next."
      }
    >
      {PHASES.map((p) => (
        <li
          key={p.key}
          className={p.key === phase ? "next" : undefined}
          aria-current={p.key === phase ? "step" : undefined}
          title={`${p.label}: ${p.about}`}
        >
          {p.key === phase && <span aria-hidden="true">▶ </span>}
          {p.label}
        </li>
      ))}
    </ol>
  );
}

/** How many decisions fit across the window; the rest is reached by scrolling. */
const SPANS = [20, 50, 200, 1000, 5000];
/** The most decisions the core sends at once. */
const MAX_FETCH = 5000;
/** Browsers limit an element's width; past this, scrolling is proportional. */
const MAX_TRACK = 8_000_000;
const LANE = 22;
const AXIS = 18;
const LABEL_W = 64;
const MAX_LANES = 6;

/**
 * The decision timeline (design, Figure 5): one column per decision, lanes
 * for each goal-stack depth with operators and impasse substates as bars,
 * an output lane with output commands and errors, a memory lane with
 * semantic and episodic memory commands and results, and a density lane of
 * firings per decision. Clicking a decision looks back at it. A run longer
 * than the window scrolls sideways; only the decisions near the visible
 * ones are fetched and drawn.
 */
export function Timeline({
  client,
  threadId,
  version,
  now,
  viewing,
  onView,
  marksPerDecision,
  onMarksPerDecision,
  phase,
  fast = false,
  stepBack,
  folded = false,
  onFold,
}: {
  client: CoreClient;
  threadId: number;
  /** Changes at every stop. */
  version: number;
  /** The decision the agent is at. */
  now: number | undefined;
  viewing: number | null;
  onView: (decision: number | null, record?: DecisionRecord) => void;
  marksPerDecision: boolean;
  onMarksPerDecision: (on: boolean) => void;
  /** The phase the agent runs next, when the kernel says. */
  phase?: string;
  /** Fast Execution is on: nothing is recorded. */
  fast?: boolean;
  /** The step-back buttons, shown after the phases (Soar-Rust only). */
  stepBack?: React.ReactNode;
  /** Only the header shows, to leave the room to the trace. */
  folded?: boolean;
  onFold?: (folded: boolean) => void;
}) {
  const [span, setSpan] = useState(50);
  const [view, setView] = useState<HistoryView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [width, setWidth] = useState(800);
  const box = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    setWidth(Math.max(200, el.clientWidth));
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => setWidth(Math.max(200, el.clientWidth)));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // The first decision in the window; null keeps the latest ones in view.
  const [anchor, setAnchor] = useState<number | null>(null);
  const last = view?.last ?? 0;
  const first = view?.first ?? 0;
  const total = last - first + 1;
  const across = Math.min(total, span);
  const end = last - across + 1;
  const start = anchor === null ? end : Math.min(end, Math.max(first, anchor));

  // Looking back at a decision out of sight scrolls to it; returning to now
  // scrolls to the latest.
  const [seenViewing, setSeenViewing] = useState(viewing);
  if (viewing !== seenViewing) {
    setSeenViewing(viewing);
    if (viewing === null) setAnchor(null);
    else if (viewing < start || viewing + 1 > start + across) setAnchor(viewing - Math.floor(across / 2));
  }

  // Fetch some decisions either side of the window, in steps, so that most
  // scrolling needs no request.
  const margin = Math.min(span, Math.floor((MAX_FETCH - span) / 3));
  const step = Math.max(1, Math.floor(margin / 2));
  const from = Math.max(0, Math.floor((start - margin) / step) * step);
  const to = from + Math.min(MAX_FETCH, span + 2 * margin + step) - 1;
  const known = view !== null;
  const range = useMemo(() => (known ? { threadId, from, to } : { threadId }), [known, threadId, from, to]);

  useEffect(() => {
    let cancelled = false;
    client
      .request<HistoryView>("soar/history", range)
      .then((v) => {
        if (cancelled) return;
        setView(v);
        setError(v.error ?? null);
      })
      .catch((e: unknown) => !cancelled && setError(String(e)));
    return () => {
      cancelled = true;
    };
  }, [client, version, range]);

  const bars = useMemo(() => (view ? spans(view.stackAtStart, view.records, view.from, view.to) : []), [view]);
  const records = useMemo(() => view?.records ?? [], [view]);
  const byDecision = useMemo(() => new Map(records.map((r) => [r.decision, r])), [records]);

  // Lanes once shown stay, so the timeline keeps its height as it scrolls.
  const [lanesSeen, setLanesSeen] = useState({ depth: 1, memory: false });
  const trueDepth = bars.reduce((d, b) => Math.max(d, b.depth), 1);
  const deepest = Math.min(MAX_LANES, Math.max(trueDepth, lanesSeen.depth));
  const lanes = Array.from({ length: deepest }, (_, i) => i + 1);
  const outputY = AXIS + deepest * LANE;
  // A memory lane (stage 5) when semantic or episodic memory was used.
  const hasMemory = lanesSeen.memory || records.some((r) => (r.memory ?? []).length > 0);
  if (deepest !== lanesSeen.depth || hasMemory !== lanesSeen.memory) {
    setLanesSeen({ depth: deepest, memory: hasMemory });
  }
  const memoryY = outputY + LANE;
  const firingsY = memoryY + (hasMemory ? LANE : 0);
  const height = firingsY + LANE + 4;
  const plotW = width - LABEL_W - 8;
  const col = plotW / across;
  // Positions inside the plot, which starts right of the lane labels.
  const x = (d: number) => (d - start) * col;
  const visible = (a: number, b: number) => b >= start && a <= start + across;
  const shown = records.filter((r) => visible(r.decision, r.decision + 1));
  const maxFirings = records.reduce((m, r) => Math.max(m, r.firings), 1);
  const ticks = tickValues(Math.ceil(start), Math.floor(start + across - 1), Math.max(2, Math.floor(plotW / 90)));

  // The scroll bar: `scrollable` pixels stand for the decisions out of sight.
  const scrollable = Math.min(MAX_TRACK, (total - across) * col);
  const scrollAt = end > first ? ((start - first) / (end - first)) * scrollable : 0;
  useLayoutEffect(() => {
    const el = box.current;
    if (el && Math.abs(el.scrollLeft - scrollAt) > 1) el.scrollLeft = scrollAt;
  }, [scrollAt, scrollable]);
  const onScroll = (e: React.UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget;
    // Not the user's doing: the pane is being hidden, shown or resized (the
    // browser may reset the position), or the timeline itself scrolled.
    if (el.clientWidth !== width || scrollable <= 0 || Math.abs(el.scrollLeft - scrollAt) <= 1) return;
    setAnchor(el.scrollLeft >= scrollable - 1 ? null : first + (el.scrollLeft / scrollable) * (end - first));
  };

  const pick = (e: React.MouseEvent<SVGSVGElement>) => {
    if (!view || records.length === 0) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const px = e.clientX - rect.left - LABEL_W;
    if (px < 0) return;
    const d = Math.min(last, Math.max(first, Math.floor(start + px / col)));
    onView(d === now ? null : d, byDecision.get(d));
  };

  return (
    <section className="panel timeline-panel" aria-label="Decision timeline">
      <div className="panel-head">
        {onFold && (
          <button
            type="button"
            className="fold-timeline"
            aria-expanded={!folded}
            title={folded ? "Show the timeline" : "Hide the timeline's lanes, to give the trace more room"}
            onClick={() => onFold(!folded)}
          >
            {folded ? "▸" : "▾"}
          </button>
        )}
        <h2>Decision timeline</h2>
        <PhaseStrip phase={phase} />
        {stepBack && (
          <span className="step-back" role="group" aria-label="Step back">
            {stepBack}
          </span>
        )}
        {!(view && view.records.length > 0) && <span className="muted range">nothing recorded yet</span>}
        {trueDepth > MAX_LANES && (
          <span className="deeper" title={`Only the top ${MAX_LANES} levels have lanes`}>
            {trueDepth - MAX_LANES} deeper level{trueDepth - MAX_LANES === 1 ? "" : "s"} not drawn
          </span>
        )}
        <span className="head-label">Display</span>
        <select
          aria-label="Decisions shown"
          title="How many decisions fit across the timeline; scroll sideways for the others"
          value={span}
          onChange={(e) => setSpan(Number(e.target.value))}
        >
          {SPANS.map((s) => (
            <option key={s} value={s}>
              {s.toLocaleString()} at a time
            </option>
          ))}
        </select>
        {anchor !== null && end > first && (
          <button type="button" title="Scroll to the latest decision" onClick={() => setAnchor(null)}>
            Latest
          </button>
        )}
        <label className="check" title="Mark the WMEs changed in the latest decision, not since the previous stop">
          <input type="checkbox" checked={marksPerDecision} onChange={(e) => onMarksPerDecision(e.target.checked)} />{" "}
          marks per decision
        </label>
        <label
          className="check"
          title={
            fast
              ? "Nothing is recorded during Fast Execution; recording resumes when it is turned off"
              : "Record every decision's changes (traces WMEs and firings in the kernel)"
          }
        >
          <input
            type="checkbox"
            disabled={fast}
            checked={view?.recording ?? true}
            onChange={(e) => {
              void client
                .request("soar/setRecording", { recording: e.target.checked })
                .then(() => client.request<HistoryView>("soar/history", range))
                .then(setView)
                .catch((err: unknown) => setError(String(err)));
            }}
          />{" "}
          record
        </label>
      </div>
      {error && <p className="error">{error}</p>}
      {view && view.gaps.length > 0 && (
        <p className="muted gaps">
          Not everything was recorded up to decision{view.gaps.length > 1 ? "s" : ""} {view.gaps.slice(-5).join(", ")}
          : Fast Execution or the record switch was off, or a command changed working memory. Looking back before{" "}
          {view.gaps.length > 1 ? "those points" : "that point"} may be inexact.
        </p>
      )}
      <div
        className="timeline-plot"
        hidden={folded}
        ref={box}
        onScroll={onScroll}
        tabIndex={0}
        role="group"
        aria-label="Decisions, scrolled sideways"
      >
        {view && records.length > 0 && (
          <div className="timeline-track" style={{ width: width + scrollable, height }}>
            <svg width={width} height={height} onClick={pick} role="img" aria-label="Timeline of decisions">
              <text x={4} y={12} className="lane-label">
                decision
              </text>
              {lanes.map((d) => (
                <text key={d} x={4} y={AXIS + (d - 1) * LANE + 15} className="lane-label">
                  {d === 1 ? "top" : d === MAX_LANES && trueDepth > MAX_LANES ? `depth ${d}+` : `depth ${d}`}
                  {d === MAX_LANES && trueDepth > MAX_LANES && (
                    <title>{`The stack goes ${trueDepth} deep here; levels below ${MAX_LANES} are not drawn`}</title>
                  )}
                </text>
              ))}
              <text x={4} y={outputY + 15} className="lane-label">
                {shown.some((r) => (r.errors ?? []).length > 0) ? (
                  <>
                    out · <tspan className="error-label">error</tspan>
                    <title>Output commands (dark marks) and errors the kernel printed (red marks)</title>
                  </>
                ) : (
                  "output"
                )}
              </text>
              {hasMemory && (
                <text x={4} y={memoryY + 15} className="lane-label">
                  memory
                </text>
              )}
              <text x={4} y={firingsY + 15} className="lane-label">
                firings
              </text>
              {/* A nested svg clips what runs past the window's edges. */}
              <svg x={LABEL_W} y={0} width={plotW} height={height} className="plot">
                {ticks.map((t) => (
                  <g key={t}>
                    <line x1={x(t) + col / 2} x2={x(t) + col / 2} y1={AXIS - 4} y2={height} className="grid" />
                    <text x={x(t) + col / 2} y={12} className="tick">
                      {t.toLocaleString()}
                    </text>
                  </g>
                ))}
                {bars
                  .filter((b) => b.depth <= MAX_LANES && visible(b.start, b.end))
                  .map((b, i) => {
                    const y = AXIS + (b.depth - 1) * LANE;
                    const bx = x(b.start);
                    const bw = Math.max(1, (b.end - b.start) * col - 1);
                    // The label stays in sight while its bar scrolls off to the left.
                    const labelX = Math.max(0, bx);
                    const labelW = Math.min(plotW, bx + bw) - labelX;
                    const isState = b.kind === "state";
                    return (
                      <g key={i} className={isState ? "bar-state" : "bar-op"}>
                        <rect
                          x={bx}
                          y={isState ? y + 1 : y + 4}
                          width={bw}
                          height={isState ? LANE - 2 : LANE - 8}
                          rx={3}
                        >
                          <title>{`${b.label} (${b.id}) · ${b.start}–${b.end - 1}`}</title>
                        </rect>
                        {labelW > 40 &&
                          (!isState ||
                            !bars.some(
                              (o) => o.kind === "operator" && o.depth === b.depth && o.start < b.end && o.end > b.start,
                            )) && (
                            <text x={labelX + 4} y={y + 15} className="bar-label">
                              {clip(isState ? `${b.label}` : b.label, labelW - 8)}
                            </text>
                          )}
                      </g>
                    );
                  })}
                {shown.map((r) => {
                  const cx = x(r.decision) + col / 2;
                  return (
                    <g key={r.decision}>
                      {(r.outputs ?? []).length > 0 && (
                        <path d={diamond(cx, outputY + LANE / 2, 5)} className="output-mark">
                          <title>{`${r.decision}: output ${r.outputs!.join(", ")}`}</title>
                        </path>
                      )}
                      {(r.errors ?? []).length > 0 && (
                        <path d={diamond(cx, outputY + LANE / 2, 5)} className="error-mark">
                          <title>{`${r.decision}: ${r.errors!.join(" · ")}`}</title>
                        </path>
                      )}
                      {(r.memory ?? []).length > 0 && (
                        <circle
                          cx={cx}
                          cy={memoryY + LANE / 2}
                          r={4}
                          className={`memory-mark ${memoryKind(r.memory!)}`}
                        >
                          <title>{`${r.decision}: ${r.memory!.join(", ")}`}</title>
                        </circle>
                      )}
                      {r.firings > 0 && (
                        <rect
                          x={x(r.decision) + col * 0.2}
                          width={Math.max(1, col * 0.6)}
                          y={firingsY + LANE - (r.firings / maxFirings) * (LANE - 4)}
                          height={(r.firings / maxFirings) * (LANE - 4)}
                          className="firing-bar"
                        >
                          <title>{`${r.decision}: ${r.firings} firings, ${r.changes} WME changes`}</title>
                        </rect>
                      )}
                      {(r.hits ?? []).length > 0 && (
                        <circle cx={cx} cy={AXIS + 4} r={5} className="hit-mark">
                          <title>{`${r.decision}: breakpoint hit`}</title>
                        </circle>
                      )}
                    </g>
                  );
                })}
                {view.gaps
                  .filter((g) => visible(g, g))
                  .map((g) => (
                    <line key={`gap${g}`} x1={x(g)} x2={x(g)} y1={AXIS} y2={height} className="gap-mark" />
                  ))}
                {now !== undefined && visible(now, now) && (
                  <g>
                    <line x1={x(now) + col / 2} x2={x(now) + col / 2} y1={AXIS - 4} y2={height} className="now-line" />
                  </g>
                )}
                {viewing !== null && visible(viewing, viewing) && (
                  <line
                    x1={x(viewing) + col / 2}
                    x2={x(viewing) + col / 2}
                    y1={AXIS - 4}
                    y2={height}
                    className="view-line"
                  />
                )}
              </svg>
            </svg>
          </div>
        )}
      </div>
    </section>
  );
}

function diamond(cx: number, cy: number, r: number): string {
  return `M${cx} ${cy - r}L${cx + r} ${cy}L${cx} ${cy + r}L${cx - r} ${cy}Z`;
}

function clip(text: string, px: number): string {
  const chars = Math.floor(px / 6.5);
  return text.length <= chars ? text : `${text.slice(0, Math.max(1, chars - 1))}…`;
}

/** Round decision numbers for the axis. */
export function tickValues(from: number, to: number, most: number): number[] {
  const n = to - from + 1;
  if (n <= 0) return [];
  const raw = n / most;
  const pow = 10 ** Math.floor(Math.log10(Math.max(1, raw)));
  const step = [1, 2, 5, 10].map((m) => m * pow).find((s) => s >= raw) ?? 10 * pow;
  const out: number[] = [];
  for (let t = Math.ceil(from / step) * step; t <= to; t += step) out.push(t);
  return out;
}
