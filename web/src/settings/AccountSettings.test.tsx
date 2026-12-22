import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ResetNotice, User } from "../protocol/generated/api";
import { choose, chosen, picker } from "../test/picker";
import { LIMITS } from "../test/user";

import { AccountSettings } from "./AccountSettings";

afterEach(() => {
  vi.unstubAllGlobals();
  delete document.documentElement.dataset.theme;
  try {
    localStorage.clear();
  } catch {
    /* no storage */
  }
});

// WEB-U-078: Your account › Account: who you are, and the theme and language the account menu also sets.
describe("WEB-U-078 the account page", () => {
  it("shows the email and role, and sets the theme and the language", () => {
    render(
      <AccountSettings
        me={{
          id: "0195d8c0-0000-7000-8000-000000000002",
          email: "member@example.invalid",
          role: "member",
          internet: "none",
          limits: LIMITS,
          features: { agent_teams: false },
        }}
      />,
    );
    expect(screen.getByText("member@example.invalid")).toBeInTheDocument();
    expect(screen.getByText("Member")).toBeInTheDocument();
    choose("Theme", "Dark");
    expect(chosen("Theme")).toBe("Dark");
    expect(chosen("Language")).toBe("English");
    fireEvent.click(picker("Language"));
    expect(
      screen.getByRole("menuitemradio", { name: /^简体中文/ }),
    ).toBeInTheDocument();
  });
});

const member: User = {
  id: "0195d8c0-0000-7000-8000-000000000002",
  email: "member@example.invalid",
  role: "member",
  internet: "none",
  limits: LIMITS,
  features: { agent_teams: false },
};
function told(notice?: ResetNotice, lastReset?: ResetNotice) {
  const cache = new QueryClient();
  const me: User = {
    ...member,
    ...(notice ? { reset_notice: notice } : {}),
    ...(lastReset ? { last_reset: lastReset } : {}),
  };
  cache.setQueryData(["session"], me);
  const fetch = vi.fn<typeof globalThis.fetch>();
  vi.stubGlobal("fetch", fetch);
  const view = render(
    <QueryClientProvider client={cache}>
      <AccountSettings me={me} />
    </QueryClientProvider>,
  );
  return { cache, fetch, view };
}

/** The statuses that say something: the Password section's FormRefusal line is empty until a save is refused. */
const saying = () =>
  screen.queryAllByRole("status").filter((status) => status.textContent);
function said() {
  const [only, ...more] = saying();
  expect(more).toEqual([]);
  return only;
}

// TEST: WEB-U-575
// ADR-0043: no email is sent, so after a reset the account page says who made the link and when, until the person
// dismisses it; the gateway keeps it until then, so it is said again in a new browser.
describe("WEB-U-575 the account page's reset notice", () => {
  it("names the administrator who made the link and the day, until dismissed", async () => {
    const { cache, fetch } = told({
      maker_email: "admin@example.invalid",
      used_at: "2026-12-15T12:00:00Z",
    });
    expect(said()).toHaveTextContent(
      "Your password was changed with a reset link made by admin@example.invalid on December 15, 2026.",
    );
    fetch.mockResolvedValueOnce(new Response(null, { status: 204 }));
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    await vi.waitFor(() =>
      expect(screen.queryByText(/reset link made by/)).toBeNull(),
    );
    expect(fetch.mock.calls[0]?.[0]).toBe("/api/v1/auth/me/reset-notice");
    expect(fetch.mock.calls[0]?.[1]?.method).toBe("DELETE");
    expect(cache.getQueryData<User>(["session"])?.reset_notice).toBeUndefined();
  });

  it("says a link made on the server without naming anyone", () => {
    told({ maker_email: null, used_at: "2026-12-15T12:00:00Z" });
    expect(said()).toHaveTextContent(
      "Your password was changed with a reset link made on the server on December 15, 2026.",
    );
  });

  it("keeps the notice and says why when dismissing fails", async () => {
    const { fetch } = told({
      maker_email: "admin@example.invalid",
      used_at: "2026-12-15T12:00:00Z",
    });
    fetch.mockResolvedValueOnce(
      Response.json(
        {
          error: {
            code: "unavailable",
            message: "diagnostic",
            retryable: true,
          },
        },
        { status: 503 },
      ),
    );
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(await screen.findByRole("alert")).toBeInTheDocument();
    expect(screen.getByText(/reset link made by/)).toBeInTheDocument();
  });

  it("says nothing without a reset", () => {
    told();
    expect(saying()).toEqual([]);
    expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull();
  });
});

// TEST: WEB-U-593
// ADR-0043, Consequences: whoever used a reset link can dismiss the notice, so the Password section always says who
// last reset the password and when, with no dismiss, until a newer reset.
describe("WEB-U-593 the Password section says who last reset the password", () => {
  const byAdmin: ResetNotice = {
    maker_email: "admin@example.invalid",
    used_at: "2026-12-15T12:00:00Z",
  };
  const password = () => screen.getByRole("region", { name: "Password" });

  it("names the administrator and the day, with nothing to dismiss", () => {
    told(undefined, byAdmin);
    expect(password()).toHaveTextContent(
      "Your password was last reset by admin@example.invalid on December 15, 2026.",
    );
    expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull();
  });

  it("says the server for a link made there", () => {
    told(undefined, { maker_email: null, used_at: "2026-12-15T12:00:00Z" });
    expect(password()).toHaveTextContent(
      "Your password was last reset on the server on December 15, 2026.",
    );
  });

  it("keeps saying it after the notice is dismissed", async () => {
    const { cache, fetch } = told(byAdmin, byAdmin);
    fetch.mockResolvedValueOnce(new Response(null, { status: 204 }));
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    await vi.waitFor(() =>
      expect(screen.queryByText(/reset link made by/)).toBeNull(),
    );
    expect(password()).toHaveTextContent(
      "Your password was last reset by admin@example.invalid on December 15, 2026.",
    );
    // The session the page reads again keeps it too: only the notice is dropped.
    expect(cache.getQueryData<User>(["session"])?.last_reset).toEqual(byAdmin);
  });

  it("says nothing before any reset", () => {
    told();
    expect(password()).not.toHaveTextContent(/last reset/);
  });
});
