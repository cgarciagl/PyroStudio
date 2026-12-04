// @vitest-environment jsdom
import { describe, it, expect, vi } from "vitest";
import { act } from "react";
import { renderHook, waitFor } from "../../../test/renderHook";

const deferred = vi.hoisted(() => [] as { resolve: (v: unknown) => void }[]);
vi.mock("../../../services/aiService", () => ({
  aiService: {
    runDatabaseAgentAi: vi.fn(() => new Promise((resolve) => deferred.push({ resolve }))),
  },
}));
vi.mock("../../../services/aiReadiness", () => ({ aiReadiness: () => ({ ready: true }) }));

import { useDatabaseAgent } from "../useDatabaseAgent";

const answer = (text: string) => ({
  final_answer: text,
  activity_steps: [],
  proposed_actions: [],
  duration_ms: 1,
  audit_entry: { total_tokens: 1 },
});

describe("useDatabaseAgent stop + new prompt (#62)", () => {
  it("a stopped request never writes to the chat nor ends the next run", async () => {
    const { result } = renderHook(() => useDatabaseAgent("db"));
    await act(async () => {
      void result.current.send("prompt A");
    });
    act(() => result.current.stop());
    await act(async () => {
      void result.current.send("prompt B");
    });
    expect(result.current.isRunning).toBe(true);

    // A finishes late: ignored, B keeps running.
    await act(async () => {
      deferred[0].resolve(answer("ANSWER A"));
    });
    // Leave time for any streaming of A to complete.
    await act(async () => new Promise((r) => setTimeout(r, 300)));
    expect(result.current.messages.some((m) => m.sender === "agent")).toBe(false);
    expect(result.current.messages.some((m) => m.text.includes("ANSWER A"))).toBe(false);
    expect(result.current.isRunning).toBe(true);

    await act(async () => {
      deferred[1].resolve(answer("ANSWER B"));
    });
    await waitFor(() => expect(result.current.isRunning).toBe(false));
    expect(result.current.messages[result.current.messages.length - 1]?.text).toBe("ANSWER B");
  });
});
