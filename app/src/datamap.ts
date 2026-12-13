// Replies of the datamap requests, and text made from them.

import type { Wme } from "./state";

export interface DatamapIssue {
  /** "attribute": not in the datamap there; "value": does not fit. */
  kind: "attribute" | "value";
  /** Where the identifier is, such as "top state ^io.input-link". */
  path: string;
  attr: string;
  values: string[];
  expected?: string;
  rules: string[];
  environment: boolean;
  count: number;
  firstDecision: number;
  lastDecision: number;
  example: Wme;
}

export interface CoverageEntry {
  path: string;
  created: boolean;
  tested: boolean;
  comment?: string;
  unseenValues?: string[];
  testedUnseen?: string[];
}

export interface DatamapCoverage {
  attributes: number;
  created: number;
  tested: number;
  neverCreated: CoverageEntry[];
  createdNotTested: CoverageEntry[];
  testedNotCreated: CoverageEntry[];
  unseenValues: CoverageEntry[];
  rules: number;
  files: number;
  missingFiles: number;
}

export interface DatamapReport {
  loaded: boolean;
  project?: string;
  /** A project found beside the files sourced. */
  suggestion?: string | null;
  vertices?: number;
  substates?: string[];
  rules?: number;
  files?: number;
  missingFiles?: number;
  fast?: boolean;
  issues?: DatamapIssue[];
  checked?: number;
  unmapped?: string[];
  coverage?: DatamapCoverage;
}

/** The attribute in its place: "top state ^io.input-link ^sensor". */
export function issueWhere(i: DatamapIssue): string {
  return `${i.path} ^${i.attr}`;
}

function percent(n: number, of: number): string {
  return of ? `${Math.round((100 * n) / of)}%` : "0%";
}

export function coverageSummary(c: DatamapCoverage): string {
  return (
    `${c.created} of ${c.attributes} datamap attributes created (${percent(c.created, c.attributes)}); ` +
    `${c.tested} tested by the project's ${c.rules} rules (${percent(c.tested, c.attributes)}).`
  );
}
