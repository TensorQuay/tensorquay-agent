import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
} from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { FileContent, SitePass } from "../protocol/generated/api";
import { conversationId } from "../test/frames";
import { LIMITS } from "../test/user";

import { FilePreview } from "./FilePreview";
import { FREEZE_MS, TICK_MS, useFreezeWatch } from "./freeze-watch";

const base = `/api/v1/conversations/${conversationId}/site/p4ss/`;
const busy =
  "<p>busy</p><script>for(const end=Date.now()+8000;Date.now()<end;);</script>";
const fetch = vi.fn();
// The app's clock, moved by the test: the page "holds" the app by moving it on between two ticks.
let clock = 1_800_000_000_000;
const visibility = { state: "visible" as DocumentVisibilityState };

beforeEach(() => {
  clock = 1_800_000_000_000;
  visibility.state = "visible";
  vi.spyOn(Date, "now").mockImplementation(() => clock);
  vi.spyOn(document, "visibilityState", "get").mockImplementation(
    () => visibility.state,
  );
  fetch.mockReset().mockImplementation((input, init?: RequestInit) => {
    const url = new URL(input as string, "http://localhost");
    if (url.pathname.endsWith("/site") && init?.method === "POST")
      return Promise.resolve(
        Response.json(
          {
            pass: "p4ss",
            folder: "site",
            url: `${base}site/`,
            expires_in_seconds: 900,
            network: { any: false, hosts: [] },
          } satisfies SitePass,
          { status: 201 },
        ),
      );
    return Promise.resolve(
      Response.json(
        {
          path: "site/busy.html",
          size: busy.length,
          modified_at: "2026-01-01T00:00:00Z",
          etag: "e1",
          binary: false,
          truncated: false,
          text: busy,
        } satisfies FileContent,
        { status: 200 },
      ),
    );
  });
  vi.stubGlobal("fetch", fetch);
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** The page holds the app for `ms`: the clock moves on, and the next tick sees the gap. */
async function hold(ms: number) {
  clock += ms;
  await act(() => new Promise((resolve) => setTimeout(resolve, TICK_MS * 2)));
}

function show() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  client.setQueryData(["session"], {
    id: "user-1",
    email: "person@example.com",
    role: "member",
    internet: "none",
    limits: LIMITS,
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  render(
    <FilePreview
      conversationId={conversationId}
      path="site/busy.html"
      onBack={vi.fn()}
    />,
    { wrapper },
  );
}

const frame = () => screen.getByTitle("Preview of busy.html");
const FROZE =
  "This page kept your browser busy for 8 seconds, so its scripts are off.";

// WEB-U-538 (plan row 12, decided for 18.3 on 21 Nov 2026): a browser that runs a preview on the app's own thread
// (WebKit) stops the app while the page is busy. Once the app's own ticks stop for over two seconds, the page is reloaded
// with its scripts off and the panel says why, with Run scripts here and Open in a new tab. Judged by what happened,
// never by the browser's name: a hidden tab's throttling, or a pause under the bound, is not a freeze.
describe("WEB-U-538 a preview that holds the app is stopped and says why", () => {
  it("says nothing while the app keeps its ticks", async () => {
    const onFreeze = vi.fn();
    renderHook(() => useFreezeWatch(true, onFreeze));
    for (let step = 0; step < 4; step++) await hold(TICK_MS);
    await hold(FREEZE_MS - TICK_MS);
    expect(onFreeze).not.toHaveBeenCalled();
  });

  it("calls a gap over the bound a freeze, with its length", async () => {
    const onFreeze = vi.fn();
    renderHook(() => useFreezeWatch(true, onFreeze));
    await hold(8_000);
    expect(onFreeze).toHaveBeenCalledTimes(1);
    expect(onFreeze.mock.calls[0]?.[0]).toBeGreaterThanOrEqual(8_000);
  });

  it("never calls a hidden tab's throttling a freeze", async () => {
    const onFreeze = vi.fn();
    renderHook(() => useFreezeWatch(true, onFreeze));
    visibility.state = "hidden";
    document.dispatchEvent(new Event("visibilitychange"));
    await hold(60_000);
    // A hidden tab ticks a minute apart at most: back in view before its next tick, the gap behind isn't counted.
    clock += 30_000;
    visibility.state = "visible";
    document.dispatchEvent(new Event("visibilitychange"));
    await hold(TICK_MS);
    expect(onFreeze).not.toHaveBeenCalled();
  });

  it("watches nothing when told not to", async () => {
    const onFreeze = vi.fn();
    renderHook(() => useFreezeWatch(false, onFreeze));
    await hold(8_000);
    expect(onFreeze).not.toHaveBeenCalled();
  });

  it("reloads the page with scripts off, says why, and offers Run scripts here and a new tab", async () => {
    show();
    await waitFor(() =>
      expect(frame().getAttribute("src")).toBe(`${base}site/busy.html`),
    );
    expect(frame().getAttribute("sandbox")).toBe("allow-scripts");
    await hold(8_000);
    expect(await screen.findByText(FROZE)).toBeTruthy();
    expect(frame().getAttribute("sandbox")).toBe("");
    expect(screen.getByText("Scripts are stopped")).toBeTruthy();
    const tab = screen.getByRole("link", {
      name: "Open busy.html in a new tab",
    });
    expect(tab.getAttribute("href")).toBe(`${base}site/busy.html`);
    expect(tab.getAttribute("target")).toBe("_blank");
    expect(tab.getAttribute("rel")).toBe("noopener noreferrer");
    // With scripts off the page can't hold the app: nothing more is said.
    await hold(8_000);
    expect(screen.getAllByText(FROZE)).toHaveLength(1);
    // Run scripts here: the page runs again, the line goes, and the watch is back.
    fireEvent.click(screen.getByRole("button", { name: "Run scripts here" }));
    expect(frame().getAttribute("sandbox")).toBe("allow-scripts");
    expect(screen.queryByText(FROZE)).toBeNull();
    await hold(3_000);
    expect(
      await screen.findByText(
        "This page kept your browser busy for 3 seconds, so its scripts are off.",
      ),
    ).toBeTruthy();
  });

  it("is left alone by a page that runs no script", async () => {
    fetch.mockImplementation((input, init?: RequestInit) => {
      const url = new URL(input as string, "http://localhost");
      if (url.pathname.endsWith("/site") && init?.method === "POST")
        return Promise.resolve(
          Response.json(
            {
              pass: "p4ss",
              folder: "site",
              url: `${base}site/`,
              expires_in_seconds: 900,
              network: { any: false, hosts: [] },
            } satisfies SitePass,
            { status: 201 },
          ),
        );
      return Promise.resolve(
        Response.json(
          {
            path: "site/busy.html",
            size: 9,
            modified_at: "2026-01-01T00:00:00Z",
            etag: "e1",
            binary: false,
            truncated: false,
            text: "<p>hi</p>",
          } satisfies FileContent,
          { status: 200 },
        ),
      );
    });
    show();
    await waitFor(() => expect(frame().getAttribute("src")).toBeTruthy());
    // Its text read (no script), the watch stops before the gap.
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "Stop scripts" })).toBeNull(),
    );
    await hold(8_000);
    expect(screen.queryByText(/kept your browser busy/)).toBeNull();
    expect(frame().getAttribute("sandbox")).toBe("allow-scripts");
  });
});
