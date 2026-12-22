// Small pieces the views share: links that the keyboard can reach, and rule
// names shown so that the part that tells them apart stays in sight.

import type { KeyboardEvent, MouseEvent } from "react";

/**
 * Props for an `<a>` that acts (it has no address to go to): Tab reaches it
 * and Enter or Space activates it, as a click does.
 */
export function act(run: (e: MouseEvent | KeyboardEvent) => void) {
  return {
    role: "link",
    tabIndex: 0,
    onClick: run as (e: MouseEvent) => void,
    onKeyDown: (e: KeyboardEvent) => {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        run(e);
      }
    },
  };
}

/** A rule name's two parts: up to its last `*`, and the rest. */
export function splitRuleName(name: string): [string, string] {
  const at = name.lastIndexOf("*", name.length - 2);
  return at <= 0 ? ["", name] : [name.slice(0, at + 1), name.slice(at + 1)];
}

/**
 * A rule name on one line. Soar rule names share long beginnings
 * (`evaluate-operator*elaborate*state*...`), so when there is not room the
 * beginning is cut, not the end; the whole name shows on hover.
 */
export function RuleName({ name }: { name: string }) {
  const [head, tail] = splitRuleName(name);
  return (
    <span className="rule-name" title={name}>
      {head && <span className="rule-name-head">{head}</span>}
      <span className="rule-name-tail">{tail}</span>
    </span>
  );
}

/** A rule name that may wrap, breaking after a `*` and not inside a word. */
export function WrappingRuleName({ name }: { name: string }) {
  const parts = name.split("*");
  return (
    <>
      {parts.map((p, i) => (
        <span key={i}>
          {p}
          {i < parts.length - 1 && (
            <>
              *<wbr />
            </>
          )}
        </span>
      ))}
    </>
  );
}
