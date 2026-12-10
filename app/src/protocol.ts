// Client side of the core's protocol: Debug Adapter Protocol messages.
// Mirrors crates/core/src/protocol.rs.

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

/** Carries one request to the core and returns its replies (response first, then events). */
export type Transport = (request: Request) => Promise<Message[]>;

/** Transport for the desktop app: the core runs in the Tauri process. */
export const tauriTransport: Transport = async (request) => {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<Message[]>("dap", { message: request });
};

export function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** A client that numbers requests and splits replies into the response and events. */
export class CoreClient {
  private seq = 1;
  private readonly transport: Transport;
  private readonly onEvent: (e: DapEvent) => void;

  constructor(transport: Transport, onEvent: (e: DapEvent) => void = () => {}) {
    this.transport = transport;
    this.onEvent = onEvent;
  }

  async request(command: string, args?: unknown): Promise<Response> {
    const replies = await this.transport({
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
    return response;
  }
}
