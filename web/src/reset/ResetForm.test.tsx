import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { expectAppLockup } from "../test/brand";

import { ResetForm } from "./ResetForm";

const replace = vi.fn();
vi.mock("next/navigation", () => ({ useRouter: () => ({ replace }) }));
const person = {
  email: "ana@example.invalid",
  expires_at: "2026-01-08T00:00:00Z",
};
const problem = (status: number, code: string, details: unknown[] = []) =>
  Promise.resolve(
    Response.json(
      { error: { code, message: "diagnostic", retryable: false, details } },
      { status },
    ),
  );
const fetch = vi.fn<typeof globalThis.fetch>();
let cache: QueryClient;
beforeEach(() => {
  replace.mockReset();
  fetch.mockReset();
  vi.stubGlobal("fetch", fetch);
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
function show(token = "synthetic-reset-token") {
  cache = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={cache}>
      <ResetForm token={token} />
    </QueryClientProvider>,
  );
}
const SECRET = "synthetic-new-password";
function fill(password: string, confirm = password) {
  fireEvent.change(screen.getByLabelText("New password"), {
    target: { value: password },
  });
  fireEvent.change(screen.getByLabelText("Confirm password"), {
    target: { value: confirm },
  });
  fireEvent.click(screen.getByRole("button", { name: "Set password" }));
}

// TEST: WEB-U-575
// ADR-0043: the reset page, like the join page. Every unusable link (unknown, used, expired, revoked, or a disabled
// account's: the gateway answers them alike) is one plain state; the person is never signed in by it.
describe("WEB-U-575 the reset page", () => {
  it("names the account and sets the new password, then sends the person to sign in", async () => {
    fetch
      .mockImplementationOnce(() => Promise.resolve(Response.json(person)))
      .mockImplementationOnce(() =>
        Promise.resolve(new Response(null, { status: 204 })),
      );
    show();
    expect(
      await screen.findByRole("heading", { name: "Choose a new password" }),
    ).toBeInTheDocument();
    const email = await screen.findByRole("textbox", { name: "Email" });
    expect(email).toHaveValue("ana@example.invalid");
    expect(email).toHaveAttribute("readonly");
    expect(screen.getByLabelText("New password")).toHaveAttribute(
      "autocomplete",
      "new-password",
    );
    expect(screen.getByLabelText("Confirm password")).toHaveAttribute(
      "autocomplete",
      "new-password",
    );
    expect(
      screen.getByRole("listitem", { name: "At least 12 characters: not met" }),
    ).toBeInTheDocument();
    fill(SECRET);
    await vi.waitFor(() =>
      expect(replace).toHaveBeenCalledWith("/login?reset=done"),
    );
    // Whose password it is goes along in this tab's memory, never in the address (WEB-U-790).
    expect(window.sessionStorage.getItem("tqa:reset-address")).toContain("@");
    expect(fetch.mock.calls[0]?.[0]).toBe("/api/v1/password-resets/lookup");
    expect(fetch.mock.calls[0]?.[1]?.body).toBe(
      JSON.stringify({ token: "synthetic-reset-token" }),
    );
    expect(fetch.mock.calls[1]?.[0]).toBe("/api/v1/password-resets/accept");
    expect(fetch.mock.calls[1]?.[1]?.body).toBe(
      JSON.stringify({ token: "synthetic-reset-token", new_password: SECRET }),
    );
    // Nobody is signed in by a reset: no session is kept for the page.
    expect(cache.getQueryData(["session"])).toBeUndefined();
  });

  it("sets the password but doesn't move a reader who has left the page", async () => {
    fetch.mockImplementationOnce(() => Promise.resolve(Response.json(person)));
    const page = show();
    await screen.findByLabelText("New password");
    let answer: (response: Response) => void = () => undefined;
    fetch.mockImplementationOnce(
      () => new Promise((resolve) => (answer = resolve)),
    );
    fill(SECRET);
    await vi.waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
    page.unmount();
    expect(fetch.mock.calls[1]?.[1]?.signal?.aborted).toBe(false);
    await act(async () => {
      answer(new Response(null, { status: 204 }));
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(replace).not.toHaveBeenCalled();
  });

  it("waits for the gateway's hashing and row lock longer than a plain request", async () => {
    fetch.mockImplementationOnce(() => Promise.resolve(Response.json(person)));
    show();
    await screen.findByLabelText("New password");
    vi.useFakeTimers();
    // As a real fetch does, the answer is dropped once the request is aborted, so a shorter timeout shows.
    fetch.mockImplementationOnce(
      (_, init) =>
        new Promise((resolve, reject) => {
          const timer = setTimeout(
            () => resolve(new Response(null, { status: 204 })),
            49_000,
          );
          init?.signal?.addEventListener("abort", () => {
            clearTimeout(timer);
            reject(new DOMException("Aborted", "AbortError"));
          });
        }),
    );
    fill(SECRET);
    await act(() => vi.advanceTimersByTimeAsync(49_000));
    vi.useRealTimers();
    await vi.waitFor(() =>
      expect(replace).toHaveBeenCalledWith("/login?reset=done"),
    );
  });

  it("shows one plain state for any unusable link", async () => {
    fetch.mockImplementationOnce(() => problem(400, "reset_invalid"));
    show();
    expect(
      await screen.findByText(
        "This reset link can’t be used. It may have expired or been used already. Ask your administrator for a new one.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Sign in" })).toHaveAttribute(
      "href",
      "/login",
    );
    expect(screen.queryByLabelText("New password")).toBeNull();
  });

  it("turns a link that stopped working before Set password into the same state", async () => {
    fetch
      .mockImplementationOnce(() => Promise.resolve(Response.json(person)))
      .mockImplementationOnce(() => problem(400, "reset_invalid"));
    show();
    await screen.findByLabelText("New password");
    fill(SECRET);
    expect(
      await screen.findByText(/This reset link can’t be used\./),
    ).toBeInTheDocument();
    expect(screen.queryByLabelText("New password")).toBeNull();
    expect(replace).not.toHaveBeenCalled();
  });

  it("says a password the gateway finds weak under the field and keeps the form", async () => {
    fetch
      .mockImplementationOnce(() => Promise.resolve(Response.json(person)))
      .mockImplementationOnce(() =>
        problem(400, "invalid_request", [
          { field: "new_password", reason: "password_weak" },
        ]),
      );
    show();
    await screen.findByLabelText("New password");
    fill("ana@example.invalid-long");
    expect(
      await screen.findByText(
        "Use at least 12 characters, not your email or a common password.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByLabelText("New password")).toHaveAttribute(
      "aria-invalid",
      "true",
    );
    expect(screen.getByLabelText("New password")).toHaveValue(
      "ana@example.invalid-long",
    );
    expect(screen.queryByText("diagnostic")).toBeNull();
    expect(replace).not.toHaveBeenCalled();
  });

  it("says a short password or two that differ, and sends nothing", async () => {
    fetch.mockImplementationOnce(() => Promise.resolve(Response.json(person)));
    show();
    const submit = await screen.findByRole("button", { name: "Set password" });
    expect(submit.closest("form")).toHaveAttribute("novalidate");
    fill("short");
    expect(
      await screen.findByText("Use at least 12 characters."),
    ).toBeInTheDocument();
    fill(SECRET, `${SECRET}-other`);
    expect(
      await screen.findByText("The two passwords don’t match."),
    ).toBeInTheDocument();
    expect(screen.getByLabelText("Confirm password")).toHaveAttribute(
      "aria-invalid",
      "true",
    );
    expect(screen.getByLabelText("Confirm password")).toHaveFocus();
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it("sends no referrer from the page, so the link in its address goes nowhere else", async () => {
    fetch.mockImplementationOnce(() => Promise.resolve(Response.json(person)));
    show();
    await screen.findByLabelText("New password");
    const referrer = document.head.querySelector('meta[name="referrer"]');
    expect(referrer).toHaveAttribute("content", "no-referrer");
    expect(document.title).toBe("Reset password · TensorQuay Agent");
  });

  it("shows the app's one lockup", () => {
    fetch.mockImplementationOnce(() => Promise.resolve(Response.json(person)));
    show();
    expectAppLockup();
  });
});
