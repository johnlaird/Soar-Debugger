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

const SPANS = [50, 200, 1000, 5000];
const LANE = 22;
const AXIS = 18;
const LABEL_W = 64;
const MAX_LANES = 6;

/**
 * The decision timeline (design, Figure 5): one column per decision, lanes
 * for each goal-stack depth with operators and impasse substates as bars,
 * an output lane with output commands and errors, a memory lane with
 * semantic and episodic memory commands and results, and a density lane of
 * firings per decision. Clicking a decision looks back at it.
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
}) {
  const [span, setSpan] = useState(200);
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

  // The window: the latest `span` decisions, or around the one viewed.
  const last = view?.last ?? 0;
  const first = view?.first ?? 0;
  let to = last;
  if (viewing !== null && (viewing < last - span + 1 || viewing > last)) {
    to = Math.min(last, viewing + Math.floor(span / 2));
  }
  const from = Math.max(first, to - span + 1);

  useEffect(() => {
    let cancelled = false;
    client
      .request<HistoryView>("soar/history", view ? { threadId, from, to } : { threadId })
      .then((v) => {
        if (cancelled) return;
        setView(v);
        setError(v.error ?? null);
      })
      .catch((e: unknown) => !cancelled && setError(String(e)));
    return () => {
      cancelled = true;
    };
    // `view` only says whether the range is known yet.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, threadId, version, from, to]);

  const bars = useMemo(() => (view ? spans(view.stackAtStart, view.records, view.from, view.to) : []), [view]);
  const records = useMemo(() => view?.records ?? [], [view]);
  const byDecision = useMemo(() => new Map(records.map((r) => [r.decision, r])), [records]);

  const deepest = Math.min(MAX_LANES, Math.max(1, ...bars.map((b) => b.depth)));
  const lanes = Array.from({ length: deepest }, (_, i) => i + 1);
  const outputY = AXIS + deepest * LANE;
  // A memory lane (stage 5) when semantic or episodic memory was used.
  const hasMemory = records.some((r) => (r.memory ?? []).length > 0);
  const memoryY = outputY + LANE;
  const firingsY = memoryY + (hasMemory ? LANE : 0);
  const height = firingsY + LANE + 4;
  const plotW = width - LABEL_W - 8;
  const n = Math.max(1, (view?.to ?? 0) - (view?.from ?? 0) + 1);
  const col = plotW / n;
  const x = (d: number) => LABEL_W + (d - (view?.from ?? 0)) * col;
  const maxFirings = Math.max(1, ...records.map((r) => r.firings));
  const ticks = tickValues(view?.from ?? 0, view?.to ?? 0, Math.max(2, Math.floor(plotW / 90)));

  const pick = (e: React.MouseEvent<SVGSVGElement>) => {
    if (!view || records.length === 0) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const px = e.clientX - rect.left;
    if (px < LABEL_W) return;
    const d = Math.round(view.from + (px - LABEL_W) / col - 0.5);
    const clamped = Math.min(view.to, Math.max(view.from, d));
    onView(clamped === now ? null : clamped, byDecision.get(clamped));
  };

  return (
    <section className="panel timeline-panel" aria-label="Decision timeline">
      <div className="panel-head">
        <h2>Decision timeline</h2>
        <PhaseStrip phase={phase} />
        {stepBack && (
          <span className="step-back" role="group" aria-label="Step back">
            {stepBack}
          </span>
        )}
        {!(view && view.records.length > 0) && <span className="muted range">nothing recorded yet</span>}
        <span className="head-label">Display</span>
        <select aria-label="Decisions shown" value={span} onChange={(e) => setSpan(Number(e.target.value))}>
          {SPANS.map((s) => (
            <option key={s} value={s}>
              last {s.toLocaleString()}
            </option>
          ))}
        </select>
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
                .then(() => client.request<HistoryView>("soar/history", { threadId }))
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
          The recording disagreed with the kernel at decision{view.gaps.length > 1 ? "s" : ""}{" "}
          {view.gaps.slice(-5).join(", ")} (a command changed working memory, or recording was off); earlier views may
          be inexact there.
        </p>
      )}
      <div className="timeline-plot" ref={box}>
        {view && records.length > 0 && (
          <svg width={width} height={height} onClick={pick} role="img" aria-label="Timeline of decisions">
            {ticks.map((t) => (
              <g key={t}>
                <line x1={x(t) + col / 2} x2={x(t) + col / 2} y1={AXIS - 4} y2={height} className="grid" />
                <text x={x(t) + col / 2} y={12} className="tick">
                  {t.toLocaleString()}
                </text>
              </g>
            ))}
            <text x={4} y={12} className="lane-label">
              decision
            </text>
            {lanes.map((d) => (
              <text key={d} x={4} y={AXIS + (d - 1) * LANE + 15} className="lane-label">
                {d === 1 ? "top" : `depth ${d}`}
              </text>
            ))}
            <text x={4} y={outputY + 15} className="lane-label">
              output
            </text>
            {hasMemory && (
              <text x={4} y={memoryY + 15} className="lane-label">
                memory
              </text>
            )}
            <text x={4} y={firingsY + 15} className="lane-label">
              firings
            </text>
            {bars
              .filter((b) => b.depth <= MAX_LANES)
              .map((b, i) => {
                const y = AXIS + (b.depth - 1) * LANE;
                const bx = x(b.start);
                const bw = Math.max(1, (b.end - b.start) * col - 1);
                const isState = b.kind === "state";
                return (
                  <g key={i} className={isState ? "bar-state" : "bar-op"}>
                    <rect x={bx} y={isState ? y + 1 : y + 4} width={bw} height={isState ? LANE - 2 : LANE - 8} rx={3}>
                      <title>{`${b.label} (${b.id}) · ${b.start}–${b.end - 1}`}</title>
                    </rect>
                    {bw > 40 &&
                      (!isState ||
                        !bars.some(
                          (o) => o.kind === "operator" && o.depth === b.depth && o.start < b.end && o.end > b.start,
                        )) && (
                        <text x={bx + 4} y={y + 15} className="bar-label">
                          {clip(isState ? `${b.label}` : b.label, bw - 8)}
                        </text>
                      )}
                  </g>
                );
              })}
            {records.map((r) => {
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
                    <circle cx={cx} cy={memoryY + LANE / 2} r={4} className={`memory-mark ${memoryKind(r.memory!)}`}>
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
              .filter((g) => g >= view.from && g <= view.to)
              .map((g) => (
                <line key={`gap${g}`} x1={x(g)} x2={x(g)} y1={AXIS} y2={height} className="gap-mark" />
              ))}
            {now !== undefined && now >= view.from && now <= view.to && (
              <g>
                <line x1={x(now) + col / 2} x2={x(now) + col / 2} y1={AXIS - 4} y2={height} className="now-line" />
              </g>
            )}
            {viewing !== null && viewing >= view.from && viewing <= view.to && (
              <line
                x1={x(viewing) + col / 2}
                x2={x(viewing) + col / 2}
                y1={AXIS - 4}
                y2={height}
                className="view-line"
              />
            )}
          </svg>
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
