import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { conversationId } from "../test/frames";
import { waiting } from "../test/waiting";

import { emptyTranscript } from "./reducer";
import { useHeldMessages } from "./use-held";

afterEach(() => vi.unstubAllGlobals());

// WEB-U-814: a watcher's reports that wait stand beside the messages in the gateway's list, never among them: a page of 18.6,
// open over the upgrade, refuses the whole list at a state it doesn't know, and with it the person's own messages.
describe("WEB-U-814 the list of waiting messages", () => {
  it("takes the reports from beside the messages", async () => {
    // An author as the gateway writes one: the page checks the answer.
    const author = {
      id: "0195d8c0-0000-7000-8000-0000000000aa",
      email: "ana@example.invalid",
    };
    const report = waiting("9", "Anna: are you open?", {
      author,
      state: "waiting",
      origin: { kind: "watcher", watcher: "w1" },
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(() =>
        Promise.resolve(
          Response.json({
            items: [waiting("7", "And the invoices, please.", { author })],
            waiting_lines: { count: 3, items: [report] },
          }),
        ),
      ),
    );
    const client = new QueryClient();
    const { result, unmount } = renderHook(
      () => useHeldMessages(conversationId, emptyTranscript(), true),
      {
        wrapper: ({ children }) => (
          <QueryClientProvider client={client}>{children}</QueryClientProvider>
        ),
      },
    );
    await waitFor(() => expect(result.current.held).toHaveLength(1));
    expect(result.current.held[0]?.id).toBe("7");
    expect(result.current.lines).toEqual({
      count: 3,
      items: [report],
    });
    unmount();
    client.clear();
  });
});
