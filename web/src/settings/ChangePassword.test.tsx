import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { User } from "../protocol/generated/api";
import { LIMITS } from "../test/user";

import { AccountSettings } from "./AccountSettings";

afterEach(() => {
  vi.unstubAllGlobals();
});

const member: User = {
  id: "0195d8c0-0000-7000-8000-000000000002",
  email: "member@example.invalid",
  role: "member",
  internet: "none",
  limits: LIMITS,
  features: { agent_teams: false },
};

function page() {
  const cache = new QueryClient();
  cache.setQueryData(["session"], member);
  const fetch = vi.fn<typeof globalThis.fetch>();
  vi.stubGlobal("fetch", fetch);
  render(
    <QueryClientProvider client={cache}>
      <AccountSettings me={member} />
    </QueryClientProvider>,
  );
  const section = screen.getByRole("region", { name: "Password" });
  const field = (name: string) =>
    within(section).getByLabelText(name, { selector: "input" });
  return {
    fetch,
    section,
    current: field("Current password"),
    next: field("New password"),
    confirm: field("Confirm new password"),
    submit: within(section).getByRole("button", { name: "Change password" }),
  };
}

function fill(
  form: ReturnType<typeof page>,
  current: string,
  next: string,
  confirm = next,
) {
  fireEvent.change(form.current, { target: { value: current } });
  fireEvent.change(form.next, { target: { value: next } });
  fireEvent.change(form.confirm, { target: { value: confirm } });
}

const refusal = (field: string, reason: string) =>
  new Response(
    JSON.stringify({
      error: {
        code: "invalid_request",
        message: "Invalid request.",
        retryable: false,
        details: [{ field, reason }],
      },
    }),
    { status: 400, headers: { "content-type": "application/json" } },
  );

const NEW = "a long new passphrase";

// TEST: WEB-U-583
// WEB-U-583 (decided on 15 Dec 2026, design password-reset §8): the account page's Password section asks for the
// current password, the new one and the new one again, with the sign-in page's password field and, under the new one,
// the rule checklist; the two new ones must match and the current one must be given before anything is sent.
describe("WEB-U-583 the account page's Password section before sending", () => {
  it("has the three password fields with their hints, and the rules under the new one", () => {
    const form = page();
    expect(form.current).toHaveAttribute("type", "password");
    expect(form.current).toHaveAttribute("autocomplete", "current-password");
    expect(form.next).toHaveAttribute("autocomplete", "new-password");
    expect(form.confirm).toHaveAttribute("autocomplete", "new-password");
    // Each its own name, so a password manager never takes the current password for the new one.
    expect(
      [form.current, form.next, form.confirm].map((input) =>
        input.getAttribute("name"),
      ),
    ).toEqual(["current-password", "new-password", "confirm-password"]);
    // Each field shows or hides what is typed.
    expect(
      within(form.section).getAllByRole("button", { name: "Show password" }),
    ).toHaveLength(3);
    fireEvent.change(form.next, { target: { value: "short" } });
    expect(
      within(form.section).getByLabelText("At least 12 characters: not met"),
    ).toBeInTheDocument();
    fireEvent.change(form.next, { target: { value: NEW } });
    expect(
      within(form.section).getByLabelText("At least 12 characters: met"),
    ).toBeInTheDocument();
    expect(
      within(form.section).getByLabelText("Does not contain your email: met"),
    ).toBeInTheDocument();
  });

  it("gives the browser's password manager the account's email, and points each field only at what it shows", () => {
    const form = page();
    const username = form.section.querySelector<HTMLInputElement>(
      'form input[autocomplete="username"]',
    );
    expect(username).toHaveValue("member@example.invalid");
    expect(username).toHaveAttribute("readonly");
    // The confirmation has the hints without the checklist: nothing it is described by is missing or the rules.
    for (const input of [form.current, form.next, form.confirm])
      for (const id of (input.getAttribute("aria-describedby") ?? "")
        .split(" ")
        .filter(Boolean))
        expect(document.getElementById(id), id).not.toBeNull();
    expect(form.confirm).not.toHaveAccessibleDescription(
      /At least 12 characters/,
    );
    expect(form.next).toHaveAccessibleDescription(/At least 12 characters/);
  });

  it("sends nothing until the current password is given and the new ones match", () => {
    const form = page();
    fireEvent.click(form.submit);
    expect(form.current).toHaveAccessibleDescription(/Enter your password\./);
    expect(form.current).toHaveFocus();
    fill(form, "old password", NEW, `${NEW}!`);
    fireEvent.click(form.submit);
    expect(form.confirm).toHaveAccessibleDescription(
      /The two passwords don’t match\./,
    );
    expect(form.confirm).toHaveFocus();
    fill(form, "old password", "too short");
    fireEvent.click(form.submit);
    expect(form.next).toHaveAccessibleDescription(
      /Use at least 12 characters\./,
    );
    expect(form.fetch).not.toHaveBeenCalled();
  });
});

// TEST: WEB-U-584
// WEB-U-584: each refusal of the gateway is said under its field in plain words, never its diagnostic; too many attempts
// is the existing "Too many attempts." with the wait.
describe("WEB-U-584 the Password section's refusals", () => {
  it.each([
    [
      "current_password",
      "password_incorrect",
      "current",
      "That isn’t your current password.",
    ],
    [
      "new_password",
      "password_weak",
      "next",
      "This password is too common or too easy to guess.",
    ],
    [
      "new_password",
      "password_unchanged",
      "next",
      "Choose a password different from your current one.",
    ],
  ] as const)("%s %s under its field", async (field, reason, input, words) => {
    const form = page();
    form.fetch.mockResolvedValueOnce(refusal(field, reason));
    fill(form, "old password", NEW);
    fireEvent.click(form.submit);
    await vi.waitFor(() =>
      expect(form[input]).toHaveAccessibleDescription(new RegExp(words)),
    );
    expect(form[input]).toHaveFocus();
    // The field's own words are the only ones said: no form message, never the diagnostic.
    expect(within(form.section).getByRole("alert")).toHaveTextContent(
      new RegExp(`^${words}$`),
    );
  });

  it("says too many attempts with the wait", async () => {
    const form = page();
    form.fetch.mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          error: {
            code: "rate_limited",
            message: "Too many requests.",
            retryable: true,
          },
        }),
        {
          status: 429,
          headers: { "content-type": "application/json", "retry-after": "30" },
        },
      ),
    );
    fill(form, "old password", NEW);
    fireEvent.click(form.submit);
    expect(await within(form.section).findByRole("alert")).toHaveTextContent(
      "Too many attempts. Try again in 30 s.",
    );
  });
});

// TEST: WEB-U-585
// WEB-U-585: a change sends the two passwords alone, says once that it was made and that every other session ended, and
// empties the fields; while it is on its way the field Enter was pressed in keeps the keyboard's focus (WEB-U-273).
describe("WEB-U-585 a changed password", () => {
  it("sends the two passwords, says so once and empties the fields", async () => {
    const form = page();
    form.fetch.mockResolvedValueOnce(new Response(null, { status: 204 }));
    fill(form, "old password", NEW);
    fireEvent.click(form.submit);
    expect(
      await within(form.section).findByText(
        "Your password was changed. You’re signed out everywhere else.",
      ),
    ).toHaveAttribute("role", "status");
    const [url, init] = form.fetch.mock.calls[0] ?? [];
    expect(url).toBe("/api/v1/auth/password");
    expect(init?.method).toBe("POST");
    expect(JSON.parse(init?.body as string)).toEqual({
      current_password: "old password",
      new_password: NEW,
    });
    expect(form.current).toHaveValue("");
    expect(form.next).toHaveValue("");
    expect(form.confirm).toHaveValue("");
    // Typing again takes the sentence away: it was about the change just made.
    fireEvent.change(form.current, { target: { value: "n" } });
    expect(
      within(form.section).queryByText(/^Your password was changed\./),
    ).toBeNull();
  });

  it("waits past the gateway's own bound for the change, two password operations and the store's", () => {
    vi.useFakeTimers();
    try {
      const form = page();
      form.fetch.mockReturnValueOnce(new Promise<Response>(() => {}));
      fill(form, "old password", NEW);
      fireEvent.click(form.submit);
      const signal = form.fetch.mock.calls[0]?.[1]?.signal;
      // The gateway's limit for this route: 30 s per password operation, twice, plus the 10 s store bound.
      vi.advanceTimersByTime(70_000);
      expect(signal?.aborted).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps the focus in the field Enter was pressed in while the change is on its way", async () => {
    const form = page();
    let answer: (response: Response) => void = () => {};
    form.fetch.mockReturnValueOnce(
      new Promise<Response>((resolve) => {
        answer = resolve;
      }),
    );
    fill(form, "old password", NEW);
    form.confirm.focus();
    fireEvent.submit(form.confirm.closest("form") as HTMLFormElement);
    await vi.waitFor(() => expect(form.fetch).toHaveBeenCalled());
    expect(form.confirm).toHaveFocus();
    expect(form.confirm).not.toBeDisabled();
    expect(form.confirm).toHaveAttribute("readonly");
    // Enter again while it is on its way sends nothing more.
    fireEvent.submit(form.confirm.closest("form") as HTMLFormElement);
    expect(form.fetch).toHaveBeenCalledTimes(1);
    answer(new Response(null, { status: 204 }));
    expect(
      await within(form.section).findByText(/^Your password was changed\./),
    ).toBeVisible();
    expect(form.confirm).toHaveFocus();
    expect(form.confirm).not.toHaveAttribute("readonly");
  });
});
