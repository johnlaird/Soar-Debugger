import { describe, expect, it } from "vitest";
import { sourceCommand } from "./files";

describe("sourceCommand", () => {
  it("uses forward slashes and braces paths with spaces", () => {
    expect(sourceCommand("/a/agent.soar")).toBe("source /a/agent.soar");
    expect(sourceCommand("C:\\My Agents\\blocks.soar")).toBe("source {C:/My Agents/blocks.soar}");
  });
});
