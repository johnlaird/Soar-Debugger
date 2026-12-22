// Client side of the core's protocol: Debug Adapter Protocol messages.
// Mirrors crates/core/src/protocol.rs; the requests and events are listed in
// crates/core/src/session.rs.

export interface Request {
  type: "request";
  seq: number;
  command: string;
  arguments?: unknown;
}

export interface Response {
  type: "response";
  seq: number;
  request_seq: number;
  success: boolean;
  command: string;
  message?: string;
  body?: Record<string, unknown>;
}

export interface DapEvent {
  type: "event";
  seq: number;
  event: string;
  body?: Record<string, unknown>;
}

export type Message = Request | Response | DapEvent;

/**
 * Carries requests to the core. `send` returns a request's replies (the
 * response first, then events it caused at once); `listen` receives events
 * the core sends later, and returns a function that stops listening.
 */
export interface Transport {
  send(request: Request): Promise<Message[]>;
  listen(onEvent: (e: DapEvent) => void): () => void;
}

/** Transport for the desktop app: the core runs in the Tauri process. */
export const tauriTransport: Transport = {
  async send(request) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<Message[]>("dap", { message: request });
  },
  listen(onEvent) {
    let stop: (() => void) | undefined;
    let stopped = false;
    void import("@tauri-apps/api/event").then(({ listen }) =>
      listen<DapEvent>("dap-event", (e) => onEvent(e.payload)).then((unlisten) => {
        if (stopped) unlisten();
        else stop = unlisten;
      }),
    );
    return () => {
      stopped = true;
      stop?.();
    };
  },
};

/** Used outside the desktop app, where there is no core. */
export const offlineTransport: Transport = {
  send: async () => {
    throw new Error("not connected to a debugger core");
  },
  listen: () => () => {},
};

/** Command-line options: `-remote -port N -agent NAME` from SpawnDebugger. */
export interface StartupOptions {
  attach: boolean;
  host: string | null;
  port: number | null;
  agent: string | null;
  ignored: string[];
}

/** The desktop app's command-line options; none outside the app. */
export async function startupOptions(): Promise<StartupOptions | null> {
  if (!inTauri()) return null;
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<StartupOptions>("startup_options");
}

export function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** A client that numbers requests and splits replies into the response and events. */
export class CoreClient {
  private seq = 1;
  private readonly transport: Transport;
  /** Receives events: those a request caused at once, and later ones. */
  onEvent: (e: DapEvent) => void;

  constructor(transport: Transport, onEvent: (e: DapEvent) => void = () => {}) {
    this.transport = transport;
    this.onEvent = onEvent;
  }

  /** Sets the function that receives events. */
  setEventHandler(onEvent: (e: DapEvent) => void) {
    this.onEvent = onEvent;
  }

  /** Starts delivering the core's later events; returns a function that stops. */
  listen(): () => void {
    return this.transport.listen((e) => this.onEvent(e));
  }

  async request<T = Record<string, unknown>>(command: string, args?: unknown): Promise<T> {
    const replies = await this.transport.send({
      type: "request",
      seq: this.seq++,
      command,
      arguments: args,
    });
    let response: Response | undefined;
    for (const m of replies) {
      if (m.type === "response") response = m;
      else if (m.type === "event") this.onEvent(m);
    }
    if (!response) throw new Error(`no response to ${command}`);
    if (!response.success) throw new Error(response.message ?? `${command} failed`);
    return (response.body ?? {}) as T;
  }
}

// ---- Shapes of the core's answers ----

export type TraceKind =
  | "decision"
  | "state"
  | "phase"
  | "subphase"
  | "firing"
  | "retraction"
  | "wmeAdd"
  | "wmeRemove"
  | "preference"
  | "print"
  | "message"
  | "warning"
  | "error"
  | "learning"
  | "command"
  | "output";

export interface TraceRow {
  index: number;
  kind: TraceKind;
  text: string;
  decision: number;
  depth: number;
  level: number;
  rule?: string;
  operator?: { id: string; name: string };
  state?: string;
  parent?: number;
  /** The agent was stepped back to before this line: what it shows was undone. */
  abandoned?: boolean;
  /** Lines hidden under this one because it is folded. */
  hidden?: number;
  /** Whether the line owns other lines and so can be folded. */
  foldable?: boolean;
}

export interface FoldSpec {
  decisions: boolean;
  substates: boolean;
  phases: boolean;
  firings: boolean;
  toggled: number[];
}

export interface ViewSpec {
  kinds: TraceKind[];
  fold: FoldSpec;
}

export interface TraceWindow {
  total: number;
  length: number;
  decision: number;
  start: number;
  rows: TraceRow[];
  /** The user's own watch (trace) settings, when the core knows them. */
  userTrace?: WatchSettings | null;
}

/** The watch settings the debugger tracks (Soar's `trace` flags). */
export interface WatchSettings {
  decisions: boolean;
  phases: boolean;
  defaultRules: boolean;
  userRules: boolean;
  chunks: boolean;
  justifications: boolean;
  templates: boolean;
  wmes: boolean;
  preferences: boolean;
}

export type SearchBy = "text" | "rule" | "operator" | "identifier";

export interface SearchResult {
  index: number | null;
  ordinal: number;
  total: number;
  unfold: number[];
  row: number | null;
}

export interface ThreadInfo {
  id: number;
  name: string;
}

export interface CompletionTarget {
  label: string;
  type?: string;
  start?: number;
  length?: number;
}
