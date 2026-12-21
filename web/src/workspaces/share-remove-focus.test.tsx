import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { fakeGateway, workspace } from "../test/workspaces";

import { ShareDialog } from "./ShareDialog";

afterEach(() => {
  vi.unstubAllGlobals();
});

const sales = workspace({ name: "Sales analysis", share_count: 3 });
const BASE = `/api/v1/workspaces/${sales.id}/shares`;
const EMAILS = [
  "ana@example.invalid",
  "bo@example.invalid",
  "cy@example.invalid",
];

/** The dialog with three people in it, each Remove answered by `answer` (at once by default). */
function dialog(
  answer: () => Promise<Response> = () =>
    Promise.resolve(new Response(null, { status: 204 })),
  reading: () => Promise<void> = () => Promise.resolve(),
) {
  let people = EMAILS.map((email, n) => ({
    user_id: `0195d8c0-0000-7000-8000-00000000000${n + 1}`,
    email,
    access: "read",
  }));
  const routes: Parameters<typeof fakeGateway>[0] = {
    [`GET ${BASE}`]: async () => {
      await reading();
      return Response.json({ items: people });
    },
  };
  for (const person of people)
    routes[`DELETE ${BASE}/${person.user_id}`] = async () => {
      const response = await answer();
      people = people.filter((other) => other.user_id !== person.user_id);
      return response;
    };
  const { fetch, calls } = fakeGateway(routes);
  vi.stubGlobal("fetch", fetch);
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ShareDialog workspace={sales} onClose={vi.fn()} />
    </QueryClientProvider>,
  );
  return calls;
}
const remove = (email: string) =>
  screen.findByRole("button", { name: `Remove ${email}` });
function pressFocused(button: HTMLElement) {
  button.focus();
  fireEvent.click(button);
}
const gone = (email: string) =>
  waitFor(() =>
    expect(
      screen.queryByRole("button", { name: `Remove ${email}` }),
    ).toBeNull(),
  );

// TEST: WEB-U-597
describe("WEB-U-597 removing someone from a shared workspace hands the focus on", () => {
  it("to the next person's Remove, then the previous one's, then the email box", async () => {
    dialog();
    pressFocused(await remove("bo@example.invalid"));
    await gone("bo@example.invalid");
    expect(await remove("cy@example.invalid")).toHaveFocus();
    pressFocused(await remove("cy@example.invalid"));
    await gone("cy@example.invalid");
    expect(await remove("ana@example.invalid")).toHaveFocus();
    pressFocused(await remove("ana@example.invalid"));
    await gone("ana@example.invalid");
    expect(screen.getByRole("textbox", { name: "Email" })).toHaveFocus();
  });

  it("keeps the pressed Remove focusable while the person is being removed", async () => {
    let finish: (response: Response) => void = () => {};
    const calls = dialog(
      () => new Promise<Response>((resolve) => (finish = resolve)),
    );
    const button = await remove("ana@example.invalid");
    pressFocused(button);
    await waitFor(() =>
      expect(button).toHaveAttribute("aria-disabled", "true"),
    );
    expect(button).not.toBeDisabled();
    // Pressed again, or another person's, while it runs: nothing more is sent.
    fireEvent.click(button);
    fireEvent.click(await remove("bo@example.invalid"));
    expect(calls.filter((call) => call.method === "DELETE")).toHaveLength(1);
    finish(new Response(null, { status: 204 }));
    await gone("ana@example.invalid");
    expect(await remove("bo@example.invalid")).toHaveFocus();
  });

  it("sends nothing for a key held down: the next person isn't removed too", async () => {
    dialog();
    const button = await remove("ana@example.invalid");
    // A prevented keydown presses nothing.
    expect(fireEvent.keyDown(button, { key: "Enter" })).toBe(true);
    expect(fireEvent.keyDown(button, { key: "Enter", repeat: true })).toBe(
      false,
    );
    expect(fireEvent.keyDown(button, { key: "Tab", repeat: true })).toBe(true);
  });

  it("stays unavailable until the list is read again, so a second press can't fail", async () => {
    let held = false;
    let read: () => void = () => {};
    const calls = dialog(undefined, () =>
      held
        ? new Promise<void>((resolve) => (read = resolve))
        : Promise.resolve(),
    );
    const button = await remove("ana@example.invalid");
    held = true;
    pressFocused(button);
    const reads = () => calls.filter((call) => call.method === "GET").length;
    await waitFor(() => expect(reads()).toBe(2));
    expect(button).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(button);
    expect(calls.filter((call) => call.method === "DELETE")).toHaveLength(1);
    read();
    await gone("ana@example.invalid");
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
