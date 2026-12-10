import { afterEach, describe, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { App } from "./App";
import type { Message, Request, Transport } from "./protocol";

afterEach(cleanup);

// A transport that answers like the core's fake kernel.
function fakeCore(): Transport {
  let seq = 1;
  let decisions = 0;
  return async (req: Request): Promise<Message[]> => {
    const ok = (body?: Record<string, unknown>): Message => ({
      type: "response",
      seq: seq++,
      request_seq: req.seq,
      success: true,
      command: req.command,
      body,
    });
    switch (req.command) {
      case "initialize":
        return [ok({ soar: { coreVersion: "0.1.0", kernel: "Fake kernel" } })];
      case "evaluate": {
        const { expression } = req.arguments as { expression: string };
        return [ok({ result: `fake: ${expression}` })];
      }
      case "next":
        decisions += 1;
        return [
          ok(),
          { type: "event", seq: seq++, event: "stopped", body: { soar: { decision: decisions } } },
        ];
      default:
        return [ok()];
    }
  };
}

describe("App", () => {
  it("shows the kernel and core version after initialize", async () => {
    render(<App transport={fakeCore()} />);
    expect(await screen.findByText("Fake kernel · core 0.1.0")).toBeTruthy();
  });

  it("sends a typed command and shows its output in the trace", async () => {
    render(<App transport={fakeCore()} />);
    const input = screen.getByLabelText("soar1>");
    fireEvent.change(input, { target: { value: "print s1" } });
    fireEvent.submit(input.closest("form")!);
    expect(await screen.findByText("fake: print s1")).toBeTruthy();
  });

  it("steps a decision and updates the counter", async () => {
    render(<App transport={fakeCore()} />);
    fireEvent.click(screen.getByText("Step decision"));
    await waitFor(() => expect(screen.getByText("Decision 1")).toBeTruthy());
  });

  it("reports when there is no core", async () => {
    const offline: Transport = async () => {
      throw new Error("not connected");
    };
    render(<App transport={offline} />);
    expect(await screen.findByText(/Not connected/)).toBeTruthy();
  });
});
