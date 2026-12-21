import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { SettingsShell } from "./SettingsShell";

vi.mock("next/navigation", () => ({
  usePathname: () => "/settings/status",
  useRouter: () => ({ push: vi.fn() }),
}));
beforeEach(() => {
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValue(
      Response.json(
        {
          error: {
            code: "store_unavailable",
            message: "event or account store is unavailable",
            retryable: true,
            reason: "unreachable",
          },
        },
        { status: 503, headers: { "retry-after": "1" } },
      ),
    ),
  );
});
afterEach(() => vi.unstubAllGlobals());

// WEB-U-675 (the database-stops design, D6): Settings › Status, where an administrator looks first, failed as every page
// did, its /auth/me 503. It says the server can't reach its database, with a Try again and no countdown.
describe("WEB-U-675 Settings say why the database is gone", () => {
  it("says the database can't be reached on Status, with a Try again", async () => {
    render(
      <QueryClientProvider
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <SettingsShell section="status">{() => <p>Status</p>}</SettingsShell>
      </QueryClientProvider>,
    );
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/can't reach its database/);
    expect(alert).not.toHaveTextContent(/Try again in/);
    expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
  });
});
