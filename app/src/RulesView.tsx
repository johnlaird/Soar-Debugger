// Stage 3: the rules layout. A rule browser grouped by source file with a
// why-not query, the rule view (match counts per condition, the failing
// condition and its closest WMEs, edits), the current instantiations with
// their bindings, and the rule's firing history. See docs/design, Figure 4.

import { useEffect, useMemo, useState, type ReactNode } from "react";
import type { CoreClient } from "./protocol";
import {
  ROLES,
  basename,
  conditionNumbers,
  filterRules,
  firingsByDecision,
  groupByFile,
  lineDiff,
  matchSummary,
  namedVariables,
  wmeText,
  type DiffLine,
  type MatchCondition,
  type RuleDetail,
  type RuleFilter,
  type RuleInfo,
  type WhyNot,
} from "./rules";
import { highlight } from "./soarText";
import type { Wme } from "./state";
import type { BreakpointStore } from "./BreakpointsPanel";
import type { Breakpoint } from "./history";
import { RuleName, act } from "./links";

/** An edit of a rule that has not been entered yet. */
export interface RuleDraft {
  rule: string;
  text: string;
}

const VISUAL_SOAR_KEY = "soar-debugger.visualSoar";

interface Props {
  client: CoreClient;
  threadId: number;
  /** Changes when the agent stops or runs a command: rules and matches are read again. */
  version: number;
  /** The decision the agent is at, for the history chart's scale. */
  decision: number;
  /** A rule to open, from a click elsewhere; `n` changes on each request. */
  open?: { name: string; n: number };
  onSelectId: (id: string) => void;
  onLocate: (traceIndex: number) => void;
  onNotice: (text: string) => void;
  /** The session's breakpoints, for "Stop on fire". */
  breakpoints: BreakpointStore;
  /** The edit in progress. The window keeps it, so it outlasts a visit to another layout. */
  draft: RuleDraft | null;
  onDraft: (draft: RuleDraft | null) => void;
}

export function RulesView({
  client,
  threadId,
  version,
  decision,
  open,
  onSelectId,
  onLocate,
  onNotice,
  breakpoints,
  draft,
  onDraft,
}: Props) {
  const stopRules = new Set(
    breakpoints.list.filter((b) => b.kind === "rule" && b.enabled).map((b) => (b.kind === "rule" ? b.name : "")),
  );
  const [rules, setRules] = useState<RuleInfo[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState<RuleFilter>({ text: "", roles: [], neverFired: false });
  const [selected, setSelectedRaw] = useState<string | null>(open?.name ?? draft?.rule ?? null);
  // A rule asked for while another has an edit that was not entered.
  const [wanted, setWanted] = useState<string | null>(null);
  const setSelected = (name: string) => {
    if (draft && draft.rule !== name) setWanted(name);
    else setSelectedRaw(name);
  };
  const [detail, setDetail] = useState<RuleDetail | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);

  const [seenOpen, setSeenOpen] = useState(open?.n);
  if (open && open.n !== seenOpen) {
    setSeenOpen(open.n);
    if (draft && draft.rule !== open.name) setWanted(open.name);
    else setSelectedRaw(open.name);
  }

  useEffect(() => {
    let cancelled = false;
    client
      .request<{ rules: RuleInfo[] }>("soar/rules", { threadId })
      .then((r) => !cancelled && (setRules(r.rules), setError(null)))
      .catch((e: unknown) => !cancelled && setError(String(e)));
    return () => {
      cancelled = true;
    };
  }, [client, threadId, version, reload]);

  useEffect(() => {
    if (!selected) return;
    let cancelled = false;
    client
      .request<RuleDetail>("soar/rule", { threadId, name: selected })
      .then((d) => !cancelled && (setDetail(d), setDetailError(null)))
      .catch((e: unknown) => !cancelled && (setDetail(null), setDetailError(String(e))));
    return () => {
      cancelled = true;
    };
  }, [client, threadId, selected, version, reload]);

  const shown = useMemo(() => (rules ? filterRules(rules, filter) : []), [rules, filter]);
  const groups = useMemo(() => groupByFile(shown), [shown]);
  const info = rules?.find((r) => r.name === selected);
  const files = new Set(rules?.map((r) => r.file).filter(Boolean)).size;

  const toggleRole = (role: string) =>
    setFilter((f) => ({
      ...f,
      roles: f.roles.includes(role) ? f.roles.filter((r) => r !== role) : [...f.roles, role],
    }));

  return (
    <div className="rules-layout">
      <section className="panel rule-browser" aria-label="Rule browser">
        <div className="panel-head">
          <h2>Rule browser</h2>
          <span className="muted">
            {rules ? `${rules.length} rules · ${files} file${files === 1 ? "" : "s"}` : ""}
          </span>
        </div>
        <input
          className="rule-filter"
          aria-label="Filter rules"
          placeholder="Filter by name"
          value={filter.text}
          onChange={(e) => setFilter({ ...filter, text: e.target.value })}
        />
        <div className="chips">
          {ROLES.filter((role) => rules?.some((r) => r.role === role)).map((role) => (
            <button
              key={role}
              type="button"
              className={`chip ${filter.roles.includes(role) ? "on" : ""}`}
              aria-pressed={filter.roles.includes(role)}
              onClick={() => toggleRole(role)}
            >
              {role}
            </button>
          ))}
          <button
            type="button"
            className={`chip ${filter.neverFired ? "on" : ""}`}
            aria-pressed={filter.neverFired}
            onClick={() => setFilter({ ...filter, neverFired: !filter.neverFired })}
          >
            never fired
          </button>
        </div>
        {error && <p className="error">{error}</p>}
        <div className="rule-list" role="listbox" aria-label="Rules">
          {groups.map((g) => (
            <div key={g.file ?? g.label} className="rule-group">
              <h3 title={g.file ?? undefined}>
                {g.label} {g.defaults && <span className="muted">(default rules)</span>}
              </h3>
              {g.rules.map((r) => (
                <div
                  key={r.name}
                  role="option"
                  aria-selected={r.name === selected}
                  className={`rule-item ${r.name === selected ? "selected" : ""}`}
                  tabIndex={0}
                  onClick={() => setSelected(r.name)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      setSelected(r.name);
                    }
                  }}
                  title={r.file ? `${r.file}:${r.line ?? "?"}` : r.kind}
                >
                  {stopRules.has(r.name) && <span className="bp-dot" title="Stops the run when it fires" />}
                  <RuleName name={r.name} />
                  <span className="count">{r.firings}</span>
                </div>
              ))}
            </div>
          ))}
          {rules && shown.length === 0 && <p className="muted">No rules match the filter.</p>}
        </div>
        <WhyNotQuery client={client} threadId={threadId} version={version} onRule={setSelected} />
      </section>

      <section className="panel rule-view" aria-label="Rule view">
        {wanted && draft && (
          <div className="banner confirm" role="alertdialog" aria-label="Unsaved edit">
            <span>
              Your edit of <span className="mono">{draft.rule}</span> has not been entered in the agent.
            </span>
            <button type="button" onClick={() => setWanted(null)}>
              Keep editing
            </button>
            <button
              type="button"
              onClick={() => {
                onDraft(null);
                setSelectedRaw(wanted);
                setWanted(null);
              }}
            >
              Discard it and open {wanted}
            </button>
          </div>
        )}
        {!selected ? (
          <p className="muted">Choose a rule, or ask why a WME is not in working memory.</p>
        ) : detailError ? (
          <p className="error">{detailError}</p>
        ) : !detail || detail.name !== selected ? (
          <p className="muted">Reading {selected}…</p>
        ) : (
          <RuleBody
            client={client}
            threadId={threadId}
            detail={detail}
            info={info}
            breakpoints={breakpoints}
            editing={draft?.rule === detail.name ? draft.text : null}
            setEditing={(text) => onDraft(text === null ? null : { rule: detail.name, text })}
            onSelectId={onSelectId}
            onChanged={(note) => {
              if (note) onNotice(note);
              setReload((r) => r + 1);
            }}
            onError={onNotice}
          />
        )}
      </section>

      <section className="panel bindings" aria-label="Instantiations">
        <div className="panel-head">
          <h2>Instantiations</h2>
          {detail && <span className="muted">{detail.name} · matching now</span>}
        </div>
        {detail && <Instantiations detail={detail} onSelectId={onSelectId} />}
      </section>

      <section className="panel history" aria-label="Firing history">
        <div className="panel-head">
          <h2>Firing history</h2>
          {detail && (
            <span className="muted">
              {detail.name} · {detail.firings} firing{detail.firings === 1 ? "" : "s"}
            </span>
          )}
        </div>
        {detail && <History detail={detail} decision={decision} onLocate={onLocate} />}
      </section>
    </div>
  );
}

function RuleBody({
  client,
  threadId,
  detail,
  info,
  breakpoints,
  editing,
  setEditing,
  onSelectId,
  onChanged,
  onError,
}: {
  client: CoreClient;
  threadId: number;
  detail: RuleDetail;
  info?: RuleInfo;
  breakpoints: BreakpointStore;
  editing: string | null;
  setEditing: (text: string | null) => void;
  onSelectId: (id: string) => void;
  onChanged: (note?: string) => void;
  onError: (text: string) => void;
}) {
  // The changed lines, shown before the rule's file is written.
  const [preview, setPreview] = useState(false);
  const [editError, setEditError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const m = detail.matches;
  const inAgent = detail.entered ?? detail.source ?? detail.text;
  const numbers = conditionNumbers(m);
  const where = detail.file ? `${basename(detail.file)}${detail.line ? ` : ${detail.line}` : ""}` : "no source file";

  const save = async (writeToFile: boolean) => {
    if (editing === null) return;
    setBusy(true);
    try {
      const r = await client.request<{ written?: string | null }>("soar/ruleEdit", {
        threadId,
        text: editing,
        writeToFile,
      });
      setEditing(null);
      setEditError(null);
      setPreview(false);
      onChanged(r.written ? `Rule entered and saved to ${r.written}.` : "Rule entered in the agent; its file is unchanged.");
    } catch (e) {
      setEditError(String(e).replace(/^Error: /, ""));
    } finally {
      setBusy(false);
    }
  };

  const openEditor = () => {
    const visualSoar = localStorage.getItem(VISUAL_SOAR_KEY) ?? "";
    // For Visual Soar's Find in Project: it cannot be sent to a rule.
    // Copied before asking, since the browser allows it only during the click.
    void navigator.clipboard?.writeText(detail.name).catch(() => {});
    client
      .request<{ opened: string; atLine: boolean; project: string | null; file: string; line: number }>("soar/openInEditor", {
        threadId,
        name: detail.name,
        file: detail.file ?? undefined,
        line: detail.line ?? undefined,
        visualSoar: visualSoar || undefined,
      })
      .then((r) => {
        const where = `${basename(r.file)}:${r.line}`;
        const find = `The rule's name is copied: paste it in Visual Soar's Search > Find in Project (Ctrl+Shift+F). It is at ${where}.`;
        onError(
          r.atLine
            ? `Opened ${detail.name} in Visual Soar (${where}).`
            : r.opened === "alreadyOpen"
              ? `Visual Soar seems to be open already. ${find} If it is not open, press Visual Soar again.`
              : r.opened === "visualSoar"
                ? `Starting Visual Soar${r.project ? ` on ${basename(r.project)}` : ""}. ${find}`
                : `Opened ${basename(r.file)} (rule at line ${r.line}). To open Visual Soar instead, set its program in Settings.`,
        );
      })
      .catch((e: unknown) => onError(String(e)));
  };

  // "Stop on fire" is a "Rule fires" breakpoint in the Breakpoints panel,
  // so every breakpoint is in one list and its hits are reported there.
  const isStop = (b: Breakpoint) => b.kind === "rule" && b.name === detail.name;
  const stops = breakpoints.list.some((b) => isStop(b) && b.enabled) || detail.breakpoint;
  const toggleBreak = () => {
    if (stops) {
      void breakpoints.send(breakpoints.list.filter((b) => !isStop(b)));
      // A `production break` set at the prompt goes too.
      if (detail.breakpoint) {
        client
          .request("soar/ruleBreak", { threadId, name: detail.name, enable: false })
          .then(() => onChanged())
          .catch((e: unknown) => onError(String(e)));
      }
    } else {
      void breakpoints.send([...breakpoints.list, { kind: "rule", name: detail.name, enabled: true }]);
    }
  };

  return (
    <>
      <div className="panel-head rule-head">
        <h2 className="mono">{detail.name}</h2>
        {info && <span className={`badge role-${info.role}`}>{info.role}</span>}
        <span className="end muted">
          <span title={detail.file ?? undefined}>{where}</span> · fired {detail.firings} time
          {detail.firings === 1 ? "" : "s"}
        </span>
        <button type="button" disabled={editing !== null} onClick={() => setEditing(inAgent)}>
          Edit
        </button>
        <button type="button" disabled={!detail.file} onClick={openEditor} title="Open the rule's project in Visual Soar and copy the rule's name, to find it there">
          Visual Soar
        </button>
        <button
          type="button"
          aria-pressed={stops}
          className={stops ? "on" : ""}
          onClick={toggleBreak}
          title="Stop the run when this rule fires. It is listed with the other breakpoints in the Run layout."
        >
          {stops ? "Stops on fire" : "Stop on fire"}
        </button>
      </div>
      {editing !== null ? (
        <div className="rule-edit">
          <textarea
            aria-label="Rule text"
            spellCheck={false}
            value={editing}
            rows={Math.min(30, editing.split("\n").length + 2)}
            onChange={(e) => (setEditing(e.target.value), setPreview(false))}
          />
          {editError && <pre className="error">{editError}</pre>}
          {preview && detail.file && (
            <div className="edit-preview" role="region" aria-label="Changes to the file">
              <p>
                These lines of <span className="mono">{detail.file}</span> will change:
              </p>
              <pre className="diff">
                {changed(detail.source ?? detail.text, editing).map((l, i) => (
                  <span key={i} className={l.kind}>
                    {l.kind === "add" ? "+ " : l.kind === "del" ? "− " : "  "}
                    {l.text}
                    {"\n"}
                  </span>
                ))}
              </pre>
              <button type="button" className="primary" disabled={busy} onClick={() => void save(true)}>
                Save to {basename(detail.file)}
              </button>
              <button type="button" disabled={busy} onClick={() => setPreview(false)}>
                Not yet
              </button>
            </div>
          )}
          <div className="edit-actions">
            <button type="button" disabled={busy} onClick={() => void save(false)}>
              Enter in agent
            </button>
            <button
              type="button"
              disabled={busy || !detail.file || preview}
              onClick={() => setPreview(true)}
              title={
                detail.file
                  ? `Also replace the rule in ${detail.file}. The changed lines are shown first.`
                  : "The rule has no source file"
              }
            >
              Enter and save to file…
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => (setEditing(null), setEditError(null), setPreview(false))}
            >
              Cancel
            </button>
          </div>
        </div>
      ) : (
        <>
          <p className={`match-summary ${m.complete > 0 ? "ok" : "no"}`}>{matchSummary(m)}</p>
          <table className="conditions">
            <thead>
              <tr>
                <th className="num">Matches</th>
                <th>Condition</th>
                <th>Closest WMEs</th>
              </tr>
            </thead>
            <tbody>
              {m.conditions.map((c, i) => (
                <ConditionRow key={i} c={c} number={numbers.get(c)} onSelectId={onSelectId} />
              ))}
            </tbody>
          </table>
          <details className="rule-text" open>
            <summary>
              {detail.entered
                ? `Rule as entered in the agent (${basename(detail.file ?? "the file")} has another version)`
                : detail.source
                  ? "Source"
                  : "Rule as the kernel prints it"}
            </summary>
            <SoarCode text={inAgent} />
          </details>
        </>
      )}
    </>
  );
}

function ConditionRow({
  c,
  number,
  onSelectId,
}: {
  c: MatchCondition;
  number?: number;
  onSelectId: (id: string) => void;
}) {
  const indent = { paddingLeft: `${c.depth * 18 + 4}px` };
  const count = c.count === undefined ? "" : c.failing ? `${c.count} ×` : String(c.count);
  const closest = c.failing ? (c.right ?? []) : [];
  return (
    <tr className={c.failing ? (c.depth === 0 ? "failing" : "failing-inner") : ""}>
      <td className="num" title={number ? `Condition ${number}` : undefined}>
        {count}
      </td>
      <td className="mono" style={indent}>
        {c.kind === "condition" ? <SoarCode text={c.text} inline /> : c.text}
      </td>
      <td className="mono closest">
        {closest.slice(0, 6).map((w) => (
          <WmeLink key={w.timetag} w={w} onSelectId={onSelectId} />
        ))}
        {closest.length > 6 && <span className="muted"> +{closest.length - 6} more</span>}
      </td>
    </tr>
  );
}

/** The lines an edit changes, with one line of context on each side. */
function changed(before: string, after: string): DiffLine[] {
  const all = lineDiff(before, after);
  const differs = (i: number) => all[i] !== undefined && all[i]?.kind !== "same";
  const out = all.filter((_, i) => differs(i) || differs(i - 1) || differs(i + 1));
  return out.length > 0 ? out : [{ kind: "same", text: "(no lines differ)" }];
}

export function WmeLink({ w, onSelectId }: { w: Wme; onSelectId: (id: string) => void }) {
  return (
    <span className="wme" title={`timetag ${w.timetag}`}>
      (<IdLink id={w.id} onSelectId={onSelectId} /> ^{w.attr} <IdLink id={w.value} onSelectId={onSelectId} />){" "}
    </span>
  );
}

export function IdLink({ id, onSelectId }: { id: string; onSelectId: (id: string) => void }) {
  if (!/^[A-Z]\d+$/.test(id)) return <>{id}</>;
  return (
    <a className="id" {...act(() => onSelectId(id))} title="Show in working memory">
      {id}
    </a>
  );
}

export function SoarCode({ text, inline }: { text: string; inline?: boolean }) {
  const spans = highlight(text, null).map((s, i) => (
    <span key={i} className={s.cls}>
      {s.text}
    </span>
  ));
  return inline ? <>{spans}</> : <pre className="soar-code">{spans}</pre>;
}

function Instantiations({ detail, onSelectId }: { detail: RuleDetail; onSelectId: (id: string) => void }) {
  const insts = detail.matches.instantiations;
  if (insts.length === 0) return <p className="muted">The rule has no complete match now.</p>;
  const vars = namedVariables(insts);
  return (
    <table className="bindings-table">
      <thead>
        <tr>
          <th>#</th>
          {vars.map((v) => (
            <th key={v} className="mono">
              {v}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {insts.map((inst, i) => (
          <tr key={i} title={inst.wmes.map(wmeText).join("\n")}>
            <td>{i + 1}</td>
            {vars.map((v) => (
              <td key={v} className="mono">
                {inst.bindings[v] !== undefined && <IdLink id={inst.bindings[v]} onSelectId={onSelectId} />}
              </td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function History({
  detail,
  decision,
  onLocate,
}: {
  detail: RuleDetail;
  decision: number;
  onLocate: (index: number) => void;
}) {
  const bars = firingsByDecision(detail.history);
  if (bars.length === 0)
    return (
      <p className="muted">
        {detail.firings > 0
          ? "Its firings were not recorded: the timeline's record switch was off, or Fast Execution was on."
          : "The rule has not fired."}
      </p>
    );
  const last = Math.max(decision, ...bars.map((b) => b.decision), 1);
  const most = Math.max(...bars.map((b) => b.count));
  const w = 600;
  const h = 90;
  const x = (d: number) => 10 + (d / last) * (w - 20);
  const charted = bars.reduce((n, b) => n + b.count, 0);
  return (
    <>
      {charted < detail.firings && (
        <p className="muted chart-note">
          The chart shows {charted} of the {detail.firings} firings: the others happened while nothing was recorded
          (the record switch off, or Fast Execution), or are older than the chart keeps.
        </p>
      )}
    <svg className="history-chart" viewBox={`0 0 ${w} ${h + 18}`} role="img" aria-label="Firings per decision">
      <line x1={10} x2={w - 10} y1={h} y2={h} className="axis" />
      {bars.map((b) => {
        const bh = 8 + (b.count / most) * (h - 14);
        return (
          <rect
            key={b.decision}
            x={x(b.decision) - 2}
            y={h - bh}
            width={4}
            height={bh}
            className="bar"
            onClick={() => onLocate(b.index)}
          >
            <title>
              {b.count} firing{b.count === 1 ? "" : "s"} after decision {b.decision} (click to show in the trace)
            </title>
          </rect>
        );
      })}
      <text x={10} y={h + 14} className="tick">
        0
      </text>
      <text x={w - 10} y={h + 14} className="tick" textAnchor="end">
        {last}
      </text>
    </svg>
    </>
  );
}

function WhyNotQuery({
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
  const [pattern, setPattern] = useState("");
  const [asked, setAsked] = useState<string | null>(null);
  const [answer, setAnswer] = useState<WhyNot | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!asked) return;
    let cancelled = false;
    client
      .request<WhyNot>("soar/whyNot", { threadId, pattern: asked })
      .then((a) => !cancelled && (setAnswer(a), setError(null)))
      .catch((e: unknown) => !cancelled && (setAnswer(null), setError(String(e))));
    return () => {
      cancelled = true;
    };
  }, [client, threadId, asked, version]);

  let body: ReactNode = null;
  if (error) body = <p className="error">{error}</p>;
  else if (answer) {
    body = (
      <>
        {answer.inMemory.length > 0 && (
          <p className="ok-note">
            In working memory now: <span className="mono">{answer.inMemory.map(wmeText).join(" ")}</span>
          </p>
        )}
        {answer.candidates.length === 0 ? (
          <p className="muted">No rule has an action that makes such a WME.</p>
        ) : (
          <>
            <p className="muted">Rules that could create it:</p>
            <ul className="why-not">
              {answer.candidates.map((c) => (
                <li key={c.rule} title={`${c.action}${c.failing ? `\nStops at ${c.failing}` : ""}`}>
                  <a className="rule mono" {...act(() => onRule(c.rule))}>
                    {c.rule}
                  </a>{" "}
                  <span className={`badge ${c.complete > 0 ? "ok" : c.matched === 0 ? "bad" : "partial"}`}>
                    {c.complete > 0 ? "matches" : `${c.matched} of ${c.total}`}
                  </span>
                </li>
              ))}
            </ul>
            {answer.more > 0 && <p className="muted">and {answer.more} more</p>}
          </>
        )}
      </>
    );
  }

  return (
    <div className="why-not-box">
      <h3>Why-not for a WME</h3>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setAsked(pattern.trim() || null);
        }}
      >
        <input
          className="mono"
          aria-label="Why-not pattern"
          placeholder="(J2 ^contents 1)"
          value={pattern}
          onChange={(e) => setPattern(e.target.value)}
        />
      </form>
      {body}
    </div>
  );
}
