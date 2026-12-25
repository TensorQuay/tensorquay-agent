import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { hydrateRoot, type Root } from "react-dom/client";
import { renderToString } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import { JoinForm } from "../join/JoinForm";
import { ResetForm } from "../reset/ResetForm";
import { Composer } from "../transcript/Composer";

import { AuthForm } from "./AuthForm";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ replace: vi.fn() }),
}));

let box: HTMLDivElement;
let root: Root | undefined;
beforeEach(() => {
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValue(Response.json({ required: false })),
  );
  box = document.createElement("div");
  document.body.append(box);
});
afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  box.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const EMAIL = "early@example.invalid";
const PASSWORD = "synthetic-early-password";
const TOKEN = "synthetic-early-token";
const input = (name: string) => {
  const found = box.querySelector<HTMLInputElement>(`input[name="${name}"]`);
  if (!found) throw new Error(`no field ${name}`);
  return found;
};
const form = (mode: "login" | "setup") => (
  <QueryClientProvider client={new QueryClient()}>
    <AuthForm mode={mode} />
  </QueryClientProvider>
);
/** The server's HTML, what the person (or a password manager) put in before the scripts ran, then the live page. */
async function typedThenLive(
  mode: "login" | "setup",
  typed: Record<string, string>,
) {
  box.innerHTML = renderToString(form(mode));
  for (const [name, value] of Object.entries(typed)) input(name).value = value;
  const recovered: unknown[] = [];
  await act(async () => {
    root = hydrateRoot(box, form(mode), {
      onRecoverableError: (error) => recovered.push(error),
    });
    await Promise.resolve();
  });
  expect(recovered, "the server's HTML was taken over as it is").toEqual([]);
  const button = screen.getByRole("button", {
    name: mode === "login" ? "Sign in" : "Create administrator",
  });
  await waitFor(() => expect(button).toBeEnabled());
  return button;
}

// WEB-U-730 (18.6.1; the nightly real-stack run of 23 Dec 2026): on a slow computer or line a person types before the
// page is live. The page's own state was still empty then, and its first redraw wrote that over the fields: the email
// and the password were gone, and a press said "Enter your email." with nothing sent.
describe("WEB-U-730 what was typed before the page is live stays", () => {
  it("login: both fields keep their text, and Sign in sends it", async () => {
    const login = vi
      .spyOn(api, "login")
      .mockReturnValue(new Promise(() => undefined));
    const button = await typedThenLive("login", {
      email: EMAIL,
      password: PASSWORD,
    });
    expect(input("email").value).toBe(EMAIL);
    expect(input("password").value).toBe(PASSWORD);
    fireEvent.click(button);
    await waitFor(() =>
      expect(login).toHaveBeenCalledWith({ email: EMAIL, password: PASSWORD }),
    );
  });

  it("setup: all three fields keep their text, the password's rules judge it, and the press sends it", async () => {
    const bootstrap = vi
      .spyOn(api, "bootstrap")
      .mockReturnValue(new Promise(() => undefined));
    const button = await typedThenLive("setup", {
      email: EMAIL,
      password: PASSWORD,
      token: TOKEN,
    });
    expect(input("email").value).toBe(EMAIL);
    expect(input("password").value).toBe(PASSWORD);
    expect(input("token").value).toBe(TOKEN);
    expect(
      box.querySelectorAll('.password-rules [aria-label*=": met"]'),
    ).toHaveLength(2);
    fireEvent.click(button);
    await waitFor(() =>
      expect(bootstrap).toHaveBeenCalledWith({
        email: EMAIL,
        password: PASSWORD,
        token: TOKEN,
      }),
    );
  });

  it("only one field typed: it stays, and the empty one is still asked for", async () => {
    const login = vi.spyOn(api, "login");
    const button = await typedThenLive("login", { email: EMAIL });
    expect(input("email").value).toBe(EMAIL);
    fireEvent.click(button);
    expect(await screen.findByText("Enter your password.")).toBeVisible();
    expect(screen.queryByText("Enter your email.")).toBeNull();
    expect(login).not.toHaveBeenCalled();
  });

  it("the message box: a message keeps its text, and Send sends it", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    const composer = (
      <Composer
        run={{ id: null, status: "idle" }}
        sandbox="ready"
        sending={false}
        cancelling={false}
        onSend={onSend}
        onStop={vi.fn(() => Promise.resolve())}
        initial
      />
    );
    box.innerHTML = renderToString(composer);
    const early = screen.getByRole<HTMLTextAreaElement>("textbox", {
      name: "Message",
    });
    early.value = "Write the monthly report";
    await act(async () => {
      root = hydrateRoot(box, composer);
      await Promise.resolve();
    });
    expect(early).toHaveValue("Write the monthly report");
    const send = screen.getByRole("button", { name: "Send" });
    expect(send).toBeEnabled();
    fireEvent.click(send);
    await waitFor(() =>
      expect(onSend).toHaveBeenCalledExactlyOnceWith(
        "Write the monthly report",
      ),
    );
  });

  it.each([
    ["join", <JoinForm key="join" token="synthetic" />],
    ["reset", <ResetForm key="reset" token="synthetic" />],
  ])(
    "%s: the server's HTML has no field yet, so nothing can be typed too early",
    (_name, page) => {
      const html = renderToString(
        <QueryClientProvider client={new QueryClient()}>
          {page}
        </QueryClientProvider>,
      );
      expect(html).toContain("<h1");
      expect(html).not.toContain("<input");
    },
  );
});
