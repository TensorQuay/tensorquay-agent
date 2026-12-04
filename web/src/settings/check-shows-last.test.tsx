import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import { fakeRoutes, probeResult, route } from "../test/routes";

import type { RouteProbe } from "./admin/routes";
import { RouteCheck } from "./RouteCheck";

/** The route's stored last check as the Models list reads it (AdminRoute.probe). */
function stored(
  state: RouteProbe["state"],
  observed = probeResult(state === "failed" ? "failed" : "verified").observed,
  secondsAgo = 8,
): RouteProbe {
  return state === "never"
    ? { state, probed_at: null, observed: null }
    : {
        state,
        probed_at: new Date(Date.now() - secondsAgo * 1000).toISOString(),
        observed,
      };
}

function show(error: ApiError, lastCheck?: RouteProbe) {
  const fake = fakeRoutes({
    routes: [route("local")],
    probes: { local: error },
  });
  render(
    <RouteCheck
      name="local"
      local
      api={fake.api}
      onClose={vi.fn()}
      onSuggest={vi.fn()}
      lastCheck={lastCheck}
      version={1}
    />,
  );
  const dialog = screen.getByRole("dialog", { name: "Check route local" });
  fireEvent.click(within(dialog).getByRole("button", { name: "Run check" }));
  return dialog;
}

// G7 (2 Dec walk of the published 18.3.3): right after install, the installer has just checked the route, so Check
// answered "Checked too recently. Try again in 7 s." with no result. The stored last check is that answer (WEB-U-562).
describe("WEB-U-562 a check refused as too soon shows the last one", () => {
  it("shows the stored verified result, its time and the wait, never the refusal", async () => {
    const dialog = show(
      new ApiError(429, "rate_limited", "x", 17),
      stored("verified"),
    );
    const result = await within(dialog).findByRole("region", {
      name: "Check result",
    });
    expect(result).toHaveTextContent("Verified: this route works for tasks.");
    expect(
      within(dialog).getByText(
        /^This is the last check, run at .*\d{1,2}:\d{2}:\d{2}.*\. A new one can run in 17 s\.$/,
      ),
    ).toBeVisible();
    expect(dialog).not.toHaveTextContent("Checked too recently");
    // A result is on screen, so the button offers to run it again.
    expect(
      within(dialog).getByRole("button", { name: "Run again" }),
    ).toBeVisible();
    // The status line announces it is the last check with the verdict, as for a check just run (WEB-U-271).
    expect(screen.getByRole("status")).toHaveTextContent(
      /This is the last check, run at .*A new one can run in 17 s\. Verified/,
    );
  });

  it("shows a stored failure with its reason, and says shortly without a wait", async () => {
    const dialog = show(
      new ApiError(429, "rate_limited", "x"),
      stored(
        "failed",
        probeResult("failed", {
          failure: {
            code: "unreachable",
            status: null,
            excerpt: null,
            suggestion: null,
          },
        } as never).observed,
      ),
    );
    const result = await within(dialog).findByRole("region", {
      name: "Check result",
    });
    expect(result).toHaveTextContent("The check failed.");
    expect(
      within(dialog).getByText(
        /^This is the last check, run at .*\. A new one can run shortly\.$/,
      ),
    ).toBeVisible();
  });

  it.each([
    ["stale", stored("stale")],
    ["never", stored("never")],
    ["absent", undefined],
    // The refusal is about a check within the last 30 s; an older stored one isn't what it refers to.
    ["six minutes old", stored("verified", undefined, 360)],
  ])(
    "keeps the refusal when the stored check is %s (it isn't the check the refusal is about)",
    async (_, lastCheck) => {
      const dialog = show(
        new ApiError(429, "rate_limited", "x", 12),
        lastCheck,
      );
      expect(
        await within(dialog).findByText(
          "Checked too recently. Try again in 12 s.",
        ),
      ).toBeVisible();
      expect(
        within(dialog).queryByRole("region", { name: "Check result" }),
      ).toBeNull();
    },
  );

  it("keeps every other refusal as it was, a stored check or not", async () => {
    const dialog = show(
      new ApiError(409, "probe_running", "x"),
      stored("verified"),
    );
    expect(
      await within(dialog).findByText(
        "A check of this route is already running.",
      ),
    ).toBeVisible();
    expect(
      within(dialog).queryByRole("region", { name: "Check result" }),
    ).toBeNull();
  });

  it("after a check in this dialog, Run again too soon shows that result, not the older stored one", async () => {
    const fresh = probeResult("failed", {
      failure: {
        code: "unreachable",
        status: null,
        excerpt: null,
        suggestion: null,
      },
    } as never);
    const fake = fakeRoutes({ routes: [route("local")] });
    const probe = vi
      .fn()
      .mockResolvedValueOnce(fresh)
      .mockRejectedValueOnce(new ApiError(429, "rate_limited", "x", 25));
    render(
      <RouteCheck
        name="local"
        local
        api={{ ...fake.api, probe }}
        onClose={vi.fn()}
        onSuggest={vi.fn()}
        // The list's stored check, read before this dialog ran one: verified, an hour-old page would say.
        lastCheck={stored("verified")}
        version={1}
      />,
    );
    const dialog = screen.getByRole("dialog", { name: "Check route local" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Run check" }));
    const first = await within(dialog).findByRole("region", {
      name: "Check result",
    });
    expect(first).toHaveTextContent("The check failed.");
    fireEvent.click(within(dialog).getByRole("button", { name: "Run again" }));
    expect(
      await within(dialog).findByText(
        /^This is the last check, run at .*\. A new one can run in 25 s\.$/,
      ),
    ).toBeVisible();
    const shown = within(dialog).getByRole("region", { name: "Check result" });
    expect(shown).toHaveTextContent("The check failed.");
    expect(shown).not.toHaveTextContent("Verified");
    expect(probe).toHaveBeenCalledTimes(2);
  });
});
