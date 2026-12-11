// Helpers for Soar text: links in trace lines, and the prompt's bracket
// balance, highlighting and bracket matching.

/** A piece of a trace line: plain text, or something a click can open. */
export type Token =
  | { kind: "text"; text: string }
  | { kind: "id"; text: string }
  | { kind: "file"; text: string; path: string; line: number };

// Identifiers (S1, O23) as whole words, and `file.soar:12` locations.
const LINK = /(\b[A-Z]\d+\b)|((?:[A-Za-z]:)?[\w./\\~-]*\.soar):(\d+)/g;

export function tokenize(text: string): Token[] {
  const out: Token[] = [];
  let last = 0;
  for (const m of text.matchAll(LINK)) {
    const at = m.index;
    // A letter-digit word inside a longer name (water-jug*S2) is not an id.
    if (m[1] && at > 0 && /[\w*-]/.test(text.charAt(at - 1))) continue;
    if (at > last) out.push({ kind: "text", text: text.slice(last, at) });
    if (m[1]) out.push({ kind: "id", text: m[1] });
    else out.push({ kind: "file", text: m[0], path: m[2] ?? "", line: Number(m[3]) });
    last = at + m[0].length;
  }
  if (last < text.length) out.push({ kind: "text", text: text.slice(last) });
  return out;
}

/**
 * How many brackets are still open at the end of `text`, ignoring those in
 * `|strings|` and `#` comments. A command with open brackets (a multi-line
 * `sp`) is not finished yet.
 */
export function openBrackets(text: string): number {
  let depth = 0;
  let inString = false;
  let inComment = false;
  for (const c of text) {
    if (inComment) {
      if (c === "\n") inComment = false;
    } else if (inString) {
      if (c === "|") inString = false;
    } else if (c === "|") inString = true;
    else if (c === "#") inComment = true;
    else if (c === "{" || c === "(") depth++;
    else if (c === "}" || c === ")") depth--;
  }
  return depth;
}

const OPEN = "{(";
const CLOSE = "})";

/** Positions of the bracket at (or just before) `caret` and its partner. */
export function matchBracket(text: string, caret: number): [number, number] | null {
  for (const at of [caret - 1, caret]) {
    if (at < 0 || at >= text.length) continue;
    const c = text.charAt(at);
    const o = OPEN.indexOf(c);
    const cl = CLOSE.indexOf(c);
    if (o >= 0) {
      let depth = 0;
      for (let i = at; i < text.length; i++) {
        if (text.charAt(i) === OPEN.charAt(o)) depth++;
        else if (text.charAt(i) === CLOSE.charAt(o) && --depth === 0) return [at, i];
      }
    } else if (cl >= 0) {
      let depth = 0;
      for (let i = at; i >= 0; i--) {
        if (text.charAt(i) === CLOSE.charAt(cl)) depth++;
        else if (text.charAt(i) === OPEN.charAt(cl) && --depth === 0) return [i, at];
      }
    }
  }
  return null;
}

export interface Span {
  text: string;
  cls?: string;
}

// Comments, |strings|, <variables>, ^attributes, -->, brackets.
const SOAR_TOKEN = /(#[^\n]*)|(\|[^|]*\|?)|(<[^\s<>]*>)|(\^[\w.\-*]+)|(-->)|([{}()])/g;

/** Splits prompt text into highlighted spans; `match` marks two brackets. */
export function highlight(text: string, match: [number, number] | null): Span[] {
  const out: Span[] = [];
  let last = 0;
  for (const m of text.matchAll(SOAR_TOKEN)) {
    const at = m.index;
    if (at > last) out.push({ text: text.slice(last, at) });
    const cls = m[1]
      ? "hl-comment"
      : m[2]
        ? "hl-string"
        : m[3]
          ? "hl-variable"
          : m[4]
            ? "hl-attribute"
            : m[5]
              ? "hl-arrow"
              : match && (at === match[0] || at === match[1])
                ? "hl-bracket hl-match"
                : "hl-bracket";
    out.push({ text: m[0], cls });
    last = at + m[0].length;
  }
  if (last < text.length) out.push({ text: text.slice(last) });
  return out;
}

/** The longest common prefix of some strings. */
export function commonPrefix(words: string[]): string {
  let prefix = words[0] ?? "";
  for (const w of words) {
    while (!w.startsWith(prefix)) prefix = prefix.slice(0, -1);
  }
  return prefix;
}

/** Commands that stop a run, which are sent even while the agent runs. */
export function isStopCommand(command: string): boolean {
  return /^\s*(stop-soar|stop|interrupt|ss|soar\s+stop)\b/.test(command);
}
