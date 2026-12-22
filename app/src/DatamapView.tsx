// The datamap layout: working memory checked against the Visual Soar
// project's datamap as the agent runs (issues), and what the run created
// and the rules test (coverage). The core loads the project by itself when
// a file inside one is sourced.

import { act } from "./links";
import { useEffect, useState } from "react";
import { pickPath } from "./files";
import { RuleLink } from "./MemoriesView";
import type { CoreClient } from "./protocol";
import {
  coverageSummary,
  issueWhere,
  type CoverageEntry,
  type DatamapIssue,
  type DatamapReport,
} from "./datamap";

type Tab = "issues" | "coverage";

interface Props {
  client: CoreClient;
  threadId: number;
  /** Changes when the agent stops or runs a command. */
  version: number;
  onNotice: (text: string) => void;
  onRule: (name: string) => void;
  /** Shows an identifier in the Run layout. */
  onSelectId: (id: string) => void;
  /** Looks back at a decision in the Run layout. */
  onShowDecision: (d: number) => void;
}

export function DatamapView({ client, threadId, version, onNotice, onRule, onSelectId, onShowDecision }: Props) {
  const [tab, setTab] = useState<Tab>("issues");
  const [report, setReport] = useState<DatamapReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);

  useEffect(() => {
    let cancelled = false;
    client
      .request<DatamapReport>("soar/datamap", { threadId, coverage: tab === "coverage" })
      .then((r) => !cancelled && (setReport(r), setError(null)))
      .catch((e: unknown) => !cancelled && setError(String(e)));
    return () => {
      cancelled = true;
    };
  }, [client, threadId, version, reload, tab]);

  const act = (command: string, args: Record<string, unknown> = {}) =>
    client
      .request(command, { threadId, ...args })
      .then(() => setReload((n) => n + 1))
      .catch((e: unknown) => onNotice(String(e)));

  const choose = () =>
    void pickPath("vsa", "Choose a Visual Soar project").then((path) => {
      if (path) void act("soar/loadDatamap", { path });
    });

  const issues = report?.issues ?? [];

  return (
    <div className="memories-layout">
      <nav className="memory-tabs" role="tablist" aria-label="Datamap">
        <button type="button" role="tab" aria-selected={tab === "issues"} onClick={() => setTab("issues")}>
          Issues{report?.loaded ? ` (${issues.length})` : ""}
        </button>
        <button type="button" role="tab" aria-selected={tab === "coverage"} onClick={() => setTab("coverage")}>
          Coverage
        </button>
        <div className="datamap-project small">
          {report?.loaded ? (
            <>
              <p title={report.project}>
                <strong>{basename(report.project ?? "")}</strong>
              </p>
              <p className="muted">
                {report.rules} rules in {report.files} files
                {report.missingFiles ? `, ${report.missingFiles} files missing` : ""}
              </p>
              <button type="button" onClick={choose}>
                Load another…
              </button>{" "}
              <button type="button" onClick={() => void act("soar/unloadDatamap")}>
                Stop checking
              </button>
            </>
          ) : (
            <>
              <p className="muted">No datamap loaded.</p>
              {report?.suggestion && (
                <button type="button" onClick={() => void act("soar/loadDatamap", { path: report.suggestion })}>
                  Load {basename(report.suggestion)}
                </button>
              )}{" "}
              <button type="button" onClick={choose}>
                Choose a project…
              </button>
            </>
          )}
        </div>
        {error && <p className="error">{error}</p>}
      </nav>
      <section className="panel memory-panel" aria-label={tab === "issues" ? "Datamap issues" : "Datamap coverage"}>
        {!report?.loaded ? (
          <NotLoaded />
        ) : tab === "issues" ? (
          <>
            <p className="muted small">
              {report.fast
                ? "Fast Execution is on: nothing is checked while it runs. "
                : `${(report.checked ?? 0).toLocaleString()} WMEs checked. `}
              {report.unmapped && report.unmapped.length > 0 && (
                <>Substates with no datamap of their own, not checked: {report.unmapped.join(", ")}. </>
              )}
              {issues.length > 0 && (
                <button type="button" onClick={() => void act("soar/clearDatamapFindings")}>
                  Clear
                </button>
              )}
            </p>
            {issues.length === 0 ? (
              <p>No WME has gone against the datamap{report.checked ? "" : " yet: run the agent"}.</p>
            ) : (
              <IssueTable issues={issues} onRule={onRule} onSelectId={onSelectId} onShowDecision={onShowDecision} />
            )}
          </>
        ) : report.coverage ? (
          <Coverage report={report} onClear={() => void act("soar/clearDatamapFindings")} />
        ) : (
          <p className="muted">Reading coverage…</p>
        )}
      </section>
    </div>
  );
}

function NotLoaded() {
  return (
    <div>
      <h3>Datamap</h3>
      <p>
        With a Visual Soar project loaded, the debugger checks every WME as the agent makes it: an attribute the
        datamap does not have where it appears, or a value of the wrong type or not among its enumerated values, is
        listed with the rule that made it (or the environment, for input). After a run, Coverage lists datamap
        attributes never created, created but never tested by a rule, and tested but never created.
      </p>
      <p className="muted">
        A project is loaded by itself when a file inside it is sourced (its .vsa.json or .vsa is in that file's folder or
        one above it).
      </p>
    </div>
  );
}

function IssueTable({
  issues,
  onRule,
  onSelectId,
  onShowDecision,
}: {
  issues: DatamapIssue[];
  onRule: (name: string) => void;
  onSelectId: (id: string) => void;
  onShowDecision: (d: number) => void;
}) {
  return (
    <table className="data-table datamap-issues">
      <thead>
        <tr>
          <th>Problem</th>
          <th>Where</th>
          <th>Values seen</th>
          <th>Made by</th>
          <th className="num">Times</th>
          <th>Decisions</th>
        </tr>
      </thead>
      <tbody>
        {issues.map((i) => (
          <tr key={`${i.kind} ${i.path} ${i.attr}`}>
            <td>
              <span className={`badge ${i.kind}`}>{i.kind === "attribute" ? "not in datamap" : "wrong value"}</span>
              {i.expected && <div className="muted small">expected {i.expected}</div>}
            </td>
            <td className="mono">
              {issueWhere(i)}
              <div className="small">
                <a
                  className="mono"
                  title="Show this WME's identifier in the Run layout"
                  {...act(() => onSelectId(i.example.id))}
                >
                  ({i.example.timetag}: {i.example.id} ^{i.example.attr} {i.example.value})
                </a>
              </div>
            </td>
            <td className="mono">{i.values.join(", ")}</td>
            <td>
              {i.rules.map((r) => (
                <div key={r}>
                  <RuleLink name={r} onRule={onRule} />
                </div>
              ))}
              {i.environment && <div className="muted">the environment (input)</div>}
              {i.rules.length === 0 && !i.environment && <span className="muted">unknown</span>}
            </td>
            <td className="num">{i.count.toLocaleString()}</td>
            <td>
              <a title="Look back at the first decision with it" {...act(() => onShowDecision(i.firstDecision))}>
                {i.firstDecision}
              </a>
              {i.lastDecision !== i.firstDecision && (
                <>
                  –
                  <a title="Look back at the latest decision with it" {...act(() => onShowDecision(i.lastDecision))}>
                    {i.lastDecision}
                  </a>
                </>
              )}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Coverage({ report, onClear }: { report: DatamapReport; onClear: () => void }) {
  const c = report.coverage!;
  return (
    <div className="datamap-coverage">
      <p>
        {coverageSummary(c)}{" "}
        <button type="button" onClick={onClear} title="Start counting again, as for a new test run">
          Reset
        </button>
      </p>
      <p className="muted small">
        Created counts every run since the datamap was loaded (or reset). Tested reads the conditions of the project's
        rules. Memory links (^epmem, ^smem, ^reward-link) and ^superstate and ^top-state are left out.
      </p>
      <CoverageList
        title="Tested by rules but never created"
        hint="Rules wait for these; nothing made them in this run."
        entries={c.testedNotCreated}
      />
      <CoverageList title="Created but never tested" hint="Nothing reads these." entries={c.createdNotTested} />
      <CoverageList title="Never created and never tested" hint="Unused parts of the datamap so far." entries={c.neverCreated} />
      <CoverageList
        title="Enumerated values never seen"
        hint="Values the datamap allows that no WME had; those rules test are marked."
        entries={c.unseenValues}
        values
      />
    </div>
  );
}

function CoverageList({
  title,
  hint,
  entries,
  values,
}: {
  title: string;
  hint: string;
  entries: CoverageEntry[];
  values?: boolean;
}) {
  return (
    <details open={entries.length > 0 && entries.length <= 40}>
      <summary>
        <strong>{title}</strong> <span className="muted">({entries.length})</span>
      </summary>
      <p className="muted small">{hint}</p>
      {entries.length === 0 ? (
        <p className="muted">None.</p>
      ) : (
        <ul className="coverage-list">
          {entries.map((e) => (
            <li key={e.path}>
              <span className="mono">{e.path}</span>
              {values && (
                <span className="mono">
                  {" "}
                  never{" "}
                  {(e.unseenValues ?? []).map((v, i) => (
                    <span key={v}>
                      {i > 0 && ", "}
                      <span className={(e.testedUnseen ?? []).includes(v) ? "tested-value" : undefined}>{v}</span>
                    </span>
                  ))}
                </span>
              )}
              {e.comment && <span className="muted"> · {e.comment}</span>}
            </li>
          ))}
        </ul>
      )}
    </details>
  );
}

function basename(path: string): string {
  return path.replace(/^.*[\\/]/, "");
}
