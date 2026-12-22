// The Run layout's "Rule matches" pane: one match of the selected rule
// shown whole, each condition beside the WME that matched it, with a pager
// when there are several. When the rule has no complete match, a partial
// match shows how far matching gets and where it stops.

import { act } from "./links";
import { useEffect, useState } from "react";
import type { CoreClient } from "./protocol";
import { alignMatch, matchSummary, shownMatches, wmeText, type RuleDetail, type RuleInfo } from "./rules";
import { SoarCode, WmeLink } from "./RulesView";

export function RuleMatches({
  client,
  threadId,
  version,
  rule,
  onRule,
  onOpenInRules,
  onSelectId,
}: {
  client: CoreClient;
  threadId: number;
  /** Changes at every stop: matches are read again. */
  version: number;
  rule: string | null;
  onRule: (rule: string) => void;
  onOpenInRules: (rule: string) => void;
  onSelectId: (id: string) => void;
}) {
  const [detail, setDetail] = useState<RuleDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [names, setNames] = useState<string[]>([]);
  const [typed, setTyped] = useState(rule ?? "");
  const [shown, setShown] = useState(0);

  const [seenRule, setSeenRule] = useState(rule);
  if (rule !== seenRule) {
    setSeenRule(rule);
    setTyped(rule ?? "");
    setShown(0);
  }

  useEffect(() => {
    let cancelled = false;
    client
      .request<{ rules: RuleInfo[] }>("soar/rules", { threadId })
      .then((r) => !cancelled && setNames(r.rules.map((x) => x.name)))
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [client, threadId, version]);

  useEffect(() => {
    if (!rule) return;
    let cancelled = false;
    client
      .request<RuleDetail>("soar/rule", { threadId, name: rule })
      .then((d) => !cancelled && (setDetail(d), setError(null)))
      .catch((e: unknown) => !cancelled && (setDetail(null), setError(String(e))));
    return () => {
      cancelled = true;
    };
  }, [client, threadId, rule, version]);

  const picker = (
    <form
      className="query-box"
      onSubmit={(e) => {
        e.preventDefault();
        if (typed.trim()) onRule(typed.trim());
      }}
    >
      <input
        aria-label="Rule"
        list="rule-match-names"
        placeholder="Rule name, or click a rule in the trace"
        value={typed}
        onChange={(e) => setTyped(e.target.value)}
      />
      <datalist id="rule-match-names">
        {names.map((n) => (
          <option key={n} value={n} />
        ))}
      </datalist>
      <button type="submit">Show</button>
    </form>
  );

  if (!rule) return <div className="rule-matches">{picker}</div>;
  if (error)
    return (
      <div className="rule-matches">
        {picker}
        <p className="error">{error}</p>
      </div>
    );
  if (!detail || detail.name !== rule)
    return (
      <div className="rule-matches">
        {picker}
        <p className="muted">Reading matches…</p>
      </div>
    );

  const m = detail.matches;
  const { complete, tokens, failing } = shownMatches(m);
  const i = Math.min(shown, Math.max(0, tokens.length - 1));
  const token = tokens[i];
  const rows = token ? alignMatch(m, token, complete ? undefined : failing) : null;

  return (
    <div className="rule-matches">
      {picker}
      <div className="rule-matches-head">
        <strong>
          <a className="rule mono" {...act(() => onOpenInRules(detail.name))} title="Open this rule in the Rules layout">
            {detail.name}
          </a>
        </strong>
        <button type="button" onClick={() => onOpenInRules(detail.name)} title="Open the rule in the Rules layout">
          Open in Rules
        </button>
      </div>
      <p className={`match-summary ${m.complete > 0 ? "ok" : "no"}`}>{matchSummary(m)}</p>
      {tokens.length > 0 && (
        <div className="pager">
          <button type="button" disabled={i === 0} onClick={() => setShown(i - 1)} aria-label="Previous match">
            ◀
          </button>
          <span>
            {complete ? "Instantiation" : "Partial match"} {i + 1} of {tokens.length}
          </span>
          <button
            type="button"
            disabled={i >= tokens.length - 1}
            onClick={() => setShown(i + 1)}
            aria-label="Next match"
          >
            ▶
          </button>
        </div>
      )}
      {token && rows ? (
        <table className="conditions match-rows">
          <thead>
            <tr>
              <th>Condition</th>
              <th>Matched by</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r, n) => (
              <tr key={n} className={r.failing ? "failing" : undefined}>
                <td className="mono" style={{ paddingLeft: `${r.condition.depth * 14 + 4}px` }}>
                  {r.condition.kind === "condition" ? <SoarCode text={r.condition.text} inline /> : r.condition.text}
                </td>
                <td className="mono">
                  {r.wme ? (
                    <WmeLink w={r.wme} onSelectId={onSelectId} />
                  ) : r.failing ? (
                    <span className="muted">
                      {r.condition.negated ? "blocked: working memory has what this tests for" : "no match: matching stops here"}
                    </span>
                  ) : r.condition.negated || r.condition.depth > 0 || r.condition.kind !== "condition" ? (
                    <span className="muted">absent, as required</span>
                  ) : null}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : token ? (
        <pre className="mono">{token.map(wmeText).join("\n")}</pre>
      ) : (
        !complete && <p className="muted">No WMEs match even its first condition.</p>
      )}
      <p className="muted small">Matches are read from the kernel each time the agent stops.</p>
    </div>
  );
}
