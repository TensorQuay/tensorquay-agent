import { readFileSync } from "node:fs";

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import type { Conversation } from "../protocol/generated/api";
import { ScreenToggle } from "../screen/ScreenToggle";
import { conversationId, frame, ready, runId } from "../test/frames";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { apply, applyAt, emptyTranscript } from "./reducer";
import { RunSentence, RunStatus } from "./RunStatus";
import type { Transcript } from "./types";
import { useTranscript } from "./use-transcript";

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
const ME = "0195d8c0-0000-7000-8000-0000000000a1";
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: ME,
      limits: { upload_bytes: 1024 },
      features: { agent_teams: false },
    },
  }),
}));

const run = (
  ...last: Parameters<typeof frame>[1][]
): ReturnType<typeof emptyTranscript> =>
  [
    frame(1, { type: "message.user", text: "Try it", attachments: [] }),
    frame(2, { type: "run.started", run_id: runId }),
    ...last.map((event, index) => frame(3 + index, event)),
  ].reduce(apply, emptyTranscript());
const queued = (ahead: number, reason?: string): Transcript => ({
  ...emptyTranscript(),
  sandbox: "queued",
  queue: { ahead, ...(reason ? { reason } : {}) } as Transcript["queue"],
});
const lost = (retry: number | null): Transcript =>
  applyAt(
    emptyTranscript(),
    {
      ...ready,
      sandbox: {
        ...ready.sandbox,
        state: "creating",
        recovery: { losses: 2, retry_in_secs: retry },
      },
    },
    Date.now(),
  );
const done = run({ type: "run.completed", run_id: runId });
const group = () => screen.getByRole("group", { name: "Run status" });

describe("WEB-U-638 the header says one word, the page the sentence", () => {
  beforeEach(() => {
    vi.spyOn(api, "files").mockResolvedValue({
      path: "",
      items: [],
      next_after: null,
    });
    vi.spyOn(api, "queuedMessages").mockResolvedValue({ items: [] });
  });

  it("shows a word for a wait for a slot, and still reads the whole", () => {
    render(<RunStatus transcript={queued(2, "slot")} />);
    expect(group()).toHaveAttribute("data-short", "Waiting…");
    expect(group()).toHaveAttribute(
      "title",
      "Waiting for a free slot · 2 ahead",
    );
    expect(screen.getByRole("status")).toHaveTextContent(
      /^Waiting for a free slot · 2 ahead$/,
    );
    expect(screen.getByRole("status")).toHaveClass("sr-only");
  });

  it.each([
    ["Waiting…", false, "Waiting for the lead to finish the team"],
    [
      "Stopped",
      true,
      "The lead stopped without finishing the team. Stop the team, or send a message.",
    ],
  ])("shows a lead's %s", (word, gaveUp, sentence) => {
    const { container } = render(
      <>
        <RunStatus
          transcript={done}
          leadWaiting={sentence}
          leadGaveUp={gaveUp}
        />
        <RunSentence
          transcript={done}
          leadWaiting={sentence}
          leadGaveUp={gaveUp}
        />
      </>,
    );
    expect(group()).toHaveAttribute("data-short", word);
    expect(group().parentElement!.hasAttribute("data-whole")).toBe(gaveUp);
    expect(screen.getByRole("status")).toHaveTextContent(sentence);
    expect(
      container.querySelector(".conversation-status ~ .run-sentence"),
    ).toHaveTextContent(sentence);
  });

  it("says the place in the queue, and follows it", () => {
    const { container, rerender } = render(
      <RunSentence transcript={queued(2, "slot")} />,
    );
    expect(container).toHaveTextContent(/^Waiting for a free slot · 2 ahead$/);
    rerender(<RunSentence transcript={queued(0, "slot")} />);
    expect(container).toHaveTextContent(/^Waiting for a free slot · next$/);
    // At the person's own limit the line says so (WEB-U-795).
    rerender(<RunSentence transcript={queued(0, "own_limit")} />);
    expect(container).toHaveTextContent(
      /^Waiting for one of your own tasks to finish\. You have as many running as allowed\.$/,
    );
    rerender(<RunSentence transcript={run()} />);
    expect(container).toBeEmptyDOMElement();
  });

  // WEB-U-912: after an upgrade a microVM task waits until its environment is built (GW-I-745).
  it("says that the environment is being prepared, and that the message goes by itself", () => {
    const words =
      "Preparing this environment. Your message goes as soon as it's ready. This can take a few minutes.";
    const { container, rerender } = render(
      <RunStatus transcript={queued(0, "environment_build")} />,
    );
    expect(screen.getByRole("status")).toHaveTextContent(words);
    expect(container.querySelector("[data-short]")).toHaveAttribute(
      "data-short",
      "Waiting…",
    );
    rerender(<RunSentence transcript={queued(0, "environment_build")} />);
    expect(container.textContent).toBe(words);
  });

  it("says a lost environment, counting down, and the header doesn't show it", () => {
    vi.useFakeTimers({ now: Date.parse("2026-12-16T08:00:00Z") });
    try {
      const transcript = lost(5);
      const { container } = render(
        <>
          <RunStatus transcript={transcript} />
          <RunSentence transcript={transcript} />
        </>,
      );
      const line = container.querySelector(".run-sentence");
      expect(line).toHaveTextContent(
        /^Environment stopped 2 times; restarting in 5 s$/,
      );
      act(() => {
        vi.advanceTimersByTime(3_000);
      });
      expect(line).toHaveTextContent(/restarting in 2 s$/);
      // The header still announces it once, off the screen; nothing of it is drawn there.
      const bar = container.querySelector(".conversation-status")!;
      expect(bar.querySelector(".environment-status")).toBeNull();
      expect(screen.getByRole("status")).toHaveTextContent("restarting in 5 s");
      // Not a second live region.
      expect(line?.closest("[role=status],[aria-live]")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it.each([
    ["a message is being sent", { sending: true }],
    ["a message wasn't sent", { failure: "Try again later." }],
    ["the team waits for its person", { waitingForYou: true }],
  ])("says nothing of the queue while %s", (_, over) => {
    const { container } = render(
      <RunSentence transcript={queued(2, "slot")} {...over} />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  it("leaves the waits that the message box explains to it", () => {
    for (const reason of ["workspace", "desktop_sessions", "own_sandbox"]) {
      const { container, unmount } = render(
        <RunSentence transcript={queued(0, reason)} />,
      );
      expect(container, reason).toBeEmptyDOMElement();
      unmount();
    }
  });

  it("stands on the task's page once, outside its header", () => {
    const conversation: Conversation = {
      id: conversationId,
      owner_id: ME,
      title: "Workspace review",
      model_route: "local",
      template: "workstation",
      pinned: false,
      title_source: "message",
      backend: "docker",
      state: "active",
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
      last_activity_at: "2026-01-01T00:00:00Z",
      workspace_id: "0195d8c0-0000-7000-8000-0000000000ff",
      mcp_servers: [],
      connectors: [],
      team: null,
    };
    vi.mocked(useTranscript).mockReturnValue({
      transcript: queued(2, "slot"),
      connection: "live",
    });
    const cache = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    cache.setQueryData(["templates"], templates);
    shellData(cache);
    cache.setQueryData(["models"], { items: [] });
    render(
      <QueryClientProvider client={cache}>
        <LiveConversation conversation={conversation} initialMessage={null} />
      </QueryClientProvider>,
    );
    const shown = screen
      .getAllByText("Waiting for a free slot · 2 ahead")
      .filter((element) => !element.classList.contains("sr-only"));
    expect(shown).toHaveLength(1);
    expect(shown[0]?.closest(".conversation-bar")).toBeNull();
    expect(shown[0]?.parentElement).toHaveClass("conversation-page");
  });
});

describe("WEB-U-638 the states that are never cut", () => {
  const whole = (props: Parameters<typeof RunStatus>[0]) => {
    const { container, unmount } = render(<RunStatus {...props} />);
    const marked = container
      .querySelector(".conversation-status")!
      .hasAttribute("data-whole");
    unmount();
    return marked;
  };

  it("marks Not sent, Failed and Stopped, from the run and from the record", () => {
    const transcript = emptyTranscript();
    expect(whole({ transcript, failure: "Try again later." })).toBe(true);
    expect(
      whole({
        transcript: run({
          type: "run.failed",
          run_id: runId,
          code: "io",
          reason: "x",
        }),
      }),
    ).toBe(true);
    expect(
      whole({ transcript: run({ type: "run.cancelled", run_id: runId }) }),
    ).toBe(true);
    expect(whole({ transcript, stored: "failed" })).toBe(true);
    expect(whole({ transcript, stored: "cancelled" })).toBe(true);
    expect(whole({ transcript: done, teamStopped: true })).toBe(true);
    expect(whole({ transcript, helperStopped: true })).toBe(true);
    // The environment never started: "Not sent" without a failed send of this page's own.
    expect(whole({ transcript: { ...transcript, sandbox: "failed" } })).toBe(
      true,
    );
  });

  // Decided on 25 Dec 2026, after a try with a message refused during a run: the header said "Not sent" and nothing said
  // that the agent worked on.
  it("says Working while a run goes, also with a message refused meanwhile, and Not sent once it has ended", () => {
    const failure = "Try again later.";
    const { container, rerender } = render(
      <RunStatus transcript={run()} failure={failure} />,
    );
    const group = () => screen.getByRole("group", { name: "Run status" });
    expect(group()).toHaveTextContent(/^Working…/);
    expect(group()).toHaveAttribute("data-tone", "info");
    expect(container).not.toHaveTextContent(failure);
    expect(container.querySelector(".run-mark")).not.toBeNull();
    rerender(<RunStatus transcript={done} failure={failure} />);
    expect(group()).toHaveAttribute("data-short", "Not sent");
    expect(group()).toHaveTextContent(failure);
    expect(container.querySelector(".run-mark")).toBeNull();
    // Waiting for an environment is no run yet: there it is still the news.
    rerender(<RunStatus transcript={queued(0, "slot")} failure={failure} />);
    expect(group()).toHaveAttribute("data-short", "Not sent");
  });

  it("leaves the running and the waiting ones to be cut", () => {
    expect(whole({ transcript: run() })).toBe(false);
    expect(whole({ transcript: queued(2, "slot") })).toBe(false);
    expect(whole({ transcript: run(), sending: true })).toBe(false);
    // "Sending…" after a run that was stopped: the word is Sending's, not Stopped's.
    expect(
      whole({
        transcript: emptyTranscript(),
        stored: "cancelled",
        sending: true,
      }),
    ).toBe(false);
    expect(whole({ transcript: run(), waitingForYou: true })).toBe(false);
    expect(whole({ transcript: done, leadWaiting: "Waiting" })).toBe(false);
    // A failed lead whose helpers work waits, so it isn't Failed.
    expect(
      whole({
        transcript: run({
          type: "run.failed",
          run_id: runId,
          code: "io",
          reason: "x",
        }),
        leadCarriesOn: { short: "Waiting…", whole: "Waiting for its helpers" },
      }),
    ).toBe(false);
  });
});

describe("WEB-U-638 short words in the header's languages", () => {
  const word = (language: string, key: string) =>
    (
      JSON.parse(readFileSync(`src/i18n/locales/${language}.json`, "utf8")) as {
        messages: Record<string, string>;
      }
    ).messages[key];

  it("says them in French and Japanese", () => {
    expect(word("fr", "run.working")).toBe("En cours…");
    expect(word("fr", "run.queued")).toBe("En file…");
    expect(word("ja", "run.starting")).toBe("起動中…");
  });
});

describe("WEB-U-638 the header's two rows on a phone", () => {
  const css = readFileSync("src/app/conversation.css", "utf8").replace(
    /\/\*[\s\S]*?\*\//g,
    "",
  );
  const phone =
    /@container task-header \(max-width: 520px\) \{([\s\S]*?)\n\}/.exec(
      css,
    )?.[1] ?? "";
  const rule = (selector: string) =>
    [...phone.matchAll(/([^{}]+)\{([^{}]*)\}/g)]
      .filter(([, names]) =>
        names!
          .split(",")
          .some(
            (name) =>
              name
                .replace(/\s+/g, " ")
                .replace(/\( /g, "(")
                .replace(/ \)/g, ")")
                .trim() === selector,
          ),
      )
      .map(([, , body]) => body!.replace(/\s+/g, " "))
      .join(" ");
  const main = ".conversation-bar-main:has(.task-choices)";

  it("breaks no line for the title or the state, and lets the state grow first", () => {
    expect(rule(`${main} > .conversation-title`)).toContain("flex: 1 1 0;");
    expect(rule(`${main} > .conversation-status`)).toContain("flex: 1000 1 0;");
    expect(rule(`${main} > .conversation-status`)).toContain(
      "max-width: max-content;",
    );
  });

  it("keeps a state that is never cut whole, and the title gives way completely", () => {
    expect(rule(`${main} > .conversation-status[data-whole]`)).toContain(
      "flex: none;",
    );
    expect(
      rule(
        `${main}:has(> .conversation-status[data-whole]) > .conversation-title`,
      ),
    ).toContain("min-width: 0;");
  });

  it("starts the second row itself: model, environment, then Screen", () => {
    expect(rule(`${main}::after`)).toContain("flex: 0 0 100%;");
    const order = (selector: string) =>
      Number(/order: (\d+)/.exec(rule(selector))?.[1]);
    expect(order(`${main}::after`)).toBe(1);
    expect(order(".conversation-pickers > .task-choices")).toBe(2);
    expect(order(".conversation-pickers > .screen-toggle")).toBe(3);
  });

  it("names the Screen button, apart from Files", () => {
    const { container } = render(
      <ScreenToggle open={false} acting onOpen={() => undefined} />,
    );
    expect(container.querySelector(".screen-toggle")).not.toBeNull();
  });
});
