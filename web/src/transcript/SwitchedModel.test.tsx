import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { Model } from "../protocol/generated/api";
import { frame } from "../test/frames";

import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";

const model = (name: string, extra: Partial<Model> = {}): Model => ({
  name,
  display_name: null,
  description: null,
  verified: true,
  model: `${name}-model`,
  protocol: "openai_chat",
  context_window: 128_000,
  vision: false,
  native_tools: true,
  reasoning: null,
  runs_on: { where: "hosted", provider: null },
  ...extra,
});

function show(items: Model[] | null) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  if (items) client.setQueryData(["models"], { items });
  const transcript = [
    frame(1, { type: "message.user", text: "Build it", attachments: [] }),
    frame(2, { type: "run.started", run_id: "run-1" }),
    frame(3, {
      type: "route.fallback",
      from: "main-route",
      to: "spare-route",
      reason: "unavailable",
    }),
  ].reduce(apply, emptyTranscript());
  render(
    <QueryClientProvider client={client}>
      <TranscriptView transcript={transcript} />
    </QueryClientProvider>,
  );
}
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

// F307 (27 Dec 2026): "Switched to spare-route (main-route unavailable)": names an administrator chose, which nobody
// else ever sees; the picker beside it said "Quick one" and "Best one".
describe("WEB-U-844 the line of a model that took over", () => {
  it("names both models as the picker does", async () => {
    show([
      model("main-route", { display_name: "Best one" }),
      model("spare-route", { display_name: "Quick one" }),
    ]);
    const line = await screen.findByText(
      "Switched to Quick one (Best one unavailable)",
    );
    expect(line).toHaveClass("transcript-notice");
    expect(document.body).not.toHaveTextContent(/-route/);
  });

  it("tells two models with one name apart, as the picker does", async () => {
    show([
      model("main-route", { display_name: "Qwen", model: "qwen-large" }),
      model("spare-route", { display_name: "Qwen", model: "qwen-small" }),
    ]);
    const line = await screen.findByText(/^Switched to Qwen/);
    expect(line).toHaveTextContent(/Qwen small.*Qwen large/);
  });

  it("keeps the recorded name of a model that is gone since", async () => {
    show([model("spare-route", { display_name: "Quick one" })]);
    expect(
      await screen.findByText("Switched to Quick one (main-route unavailable)"),
    ).toBeVisible();
  });

  it("keeps the recorded names when the list of models can't be read", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(() => Promise.reject(new TypeError("offline"))),
    );
    show(null);
    expect(
      await screen.findByText(
        "Switched to spare-route (main-route unavailable)",
      ),
    ).toBeVisible();
  });
});
