import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api, ApiError } from "../api/client";

import { AuthForm } from "./AuthForm";

vi.mock("next/navigation", () => ({ useRouter: () => ({ replace: vi.fn() }) }));
beforeEach(() => {
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValue(Response.json({ required: false })),
  );
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const full = () =>
  new ApiError(
    503,
    "store_unavailable",
    "event or account store is unavailable",
    1,
    [],
    undefined,
    "disk_full",
  );

// WEB-U-674 (the database-stops design, D6): the page an administrator meets first, while the database's disk is full,
// said "Something went wrong. Please try again. Try again in 1 s." It says why, with no countdown, and keeps what was
// typed for the next press.
describe("WEB-U-674 sign-in and first set-up say why the database is gone", () => {
  it.each(["login", "setup"] as const)(
    "%s says the disk is full",
    async (mode) => {
      vi.spyOn(api, mode === "login" ? "login" : "bootstrap").mockRejectedValue(
        full(),
      );
      render(
        <QueryClientProvider client={new QueryClient()}>
          <AuthForm mode={mode} />
        </QueryClientProvider>,
      );
      fireEvent.change(screen.getByLabelText("Email"), {
        target: { value: "admin@example.invalid" },
      });
      fireEvent.change(screen.getByLabelText("Password"), {
        target: { value: "synthetic-test-password" },
      });
      if (mode === "setup")
        fireEvent.change(screen.getByLabelText("Setup token"), {
          target: { value: "synthetic-bootstrap" },
        });
      fireEvent.click(
        screen.getByRole("button", {
          name: mode === "login" ? "Sign in" : "Create administrator",
        }),
      );
      const alert = await screen.findByRole("alert");
      expect(alert).toHaveTextContent(/database has no disk space left/);
      expect(alert).not.toHaveTextContent(/Try again in|Something went wrong/);
      expect(screen.getByLabelText("Email")).toHaveValue(
        "admin@example.invalid",
      );
    },
  );
});
