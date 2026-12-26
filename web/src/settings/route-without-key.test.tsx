import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { showModels } from "../test/models-app";
import { choose } from "../test/picker";
import { fakeRoutes, probeResult, route } from "../test/routes";

/** Replaced by the harness once it renders (showModels). */
const router = vi.hoisted(() => ({ push: vi.fn<(href: string) => void>() }));
vi.mock("next/navigation", () => ({ useRouter: () => router }));
vi.mock("next/link", async () => {
  const { createElement } = await import("react");
  return {
    default: ({ href, children, ...rest }: Record<string, unknown>) =>
      createElement("a", { href, ...rest }, children as never),
  };
});

// Obviously fake: never a real provider key.
const KEY = "fake-provider-key-0001";
const KEYLESS = { auth: { kind: "none" }, key_ref: null } as const;
const REFUSED = probeResult("failed", {
  ok: false,
  tool_call: "not_run",
  round_trip: "not_run",
  failure: { code: "auth_rejected", status: 401, excerpt: "no key given" },
});

const form = () => {
  const found = screen
    .getByRole("group", { name: "Save or cancel" })
    .closest("form");
  if (!found) throw new Error("The page is a form");
  return within(found);
};
async function openEdit() {
  fireEvent.click(
    await screen.findByRole("link", { name: "Edit route Local model" }),
  );
  await screen.findByRole("group", { name: "Save or cancel" });
}
const press = (name: string) =>
  fireEvent.click(form().getByRole("button", { name }));
const keyBox = () => form().getByLabelText("Key", { selector: "input" });
const type = (value: string) =>
  fireEvent.change(keyBox(), { target: { value } });
async function check() {
  fireEvent.click(
    await screen.findByRole("button", {
      name: "More actions for route Local model",
    }),
  );
  fireEvent.click(
    screen.getByRole("menuitem", { name: "Check route Local model" }),
  );
  const dialog = within(await screen.findByRole("dialog"));
  fireEvent.click(dialog.getByRole("button", { name: "Run check" }));
  await dialog.findByRole("region", { name: "Check result" });
  return dialog;
}

// A route saved without a key hid the way to give it one under Advanced, and its check blamed "the route's key".
describe("WEB-U-792 a saved route without a key is asked for one where the key belongs", () => {
  it("asks whether it needs a key, takes it there, and saves the route with it", async () => {
    const fake = fakeRoutes({ routes: [route("local", KEYLESS)] });
    showModels(fake.api, router);
    await openEdit();
    const needs = form().getByRole("checkbox", { name: "It needs a key" });
    expect(needs).not.toBeChecked();
    expect(form().queryByLabelText("Key", { selector: "input" })).toBeNull();
    fireEvent.click(needs);
    type(KEY);
    press("Save");
    expect(await screen.findByText("Saved route Local model.")).toBeVisible();
    expect(fake.secretWrites).toEqual([{ name: "local-key", value: KEY }]);
    expect(fake.allowCalls).toEqual([
      {
        ref: "secrets/local-key",
        consumer: { kind: "route", name: "local" },
      },
    ]);
    expect(fake.writes).toHaveLength(1);
    expect(fake.writes[0]?.fields).toMatchObject({
      auth: { kind: "bearer" },
      key_ref: "secrets/local-key",
    });
    expect(document.body.innerHTML).not.toContain(KEY);
  });

  it("goes back to no key when the box is unticked", async () => {
    const fake = fakeRoutes({ routes: [route("local", KEYLESS)] });
    showModels(fake.api, router);
    await openEdit();
    const needs = () =>
      form().getByRole("checkbox", { name: "It needs a key" });
    fireEvent.click(needs());
    fireEvent.click(needs());
    press("Save");
    expect(await screen.findByText("Saved route Local model.")).toBeVisible();
    expect(fake.secretWrites).toEqual([]);
    expect(fake.writes[0]?.fields).toMatchObject(KEYLESS);
  });

  it("keeps the way a key is sent when it is taken away and given back", async () => {
    const auth = { kind: "header", name: "x-api-key" } as const;
    const fake = fakeRoutes({
      routes: [route("local", { auth })],
      secrets: ["secrets/local"],
    });
    showModels(fake.api, router);
    await openEdit();
    expect(
      form().queryByRole("checkbox", { name: "It needs a key" }),
    ).toBeNull();
    choose("Send the key", "No key");
    expect(form().getByText("This route sends no key.")).toBeVisible();
    fireEvent.click(form().getByRole("checkbox", { name: "It needs a key" }));
    press("Save");
    expect(await screen.findByText("Saved route Local model.")).toBeVisible();
    expect(fake.writes[0]?.fields).toMatchObject({
      auth,
      key_ref: "secrets/local",
    });
  });

  it("says that the route has no key when the server asks for one, and leads to its box", async () => {
    const fake = fakeRoutes({
      routes: [route("local", KEYLESS)],
      probes: { local: REFUSED },
    });
    showModels(fake.api, router);
    const dialog = await check();
    const words =
      "The check failed. The server asks for a key, and this route has none.";
    expect(
      within(dialog.getByRole("region", { name: "Check result" })).getByText(
        words,
      ),
    ).toBeVisible();
    // Heard as well as seen.
    expect(dialog.getByRole("status")).toHaveTextContent(words);
    expect(dialog.queryByText(/refused the route/)).toBeNull();
    fireEvent.click(dialog.getByRole("button", { name: "Add a key" }));
    await screen.findByRole("group", { name: "Save or cancel" });
    expect(
      form().getByRole("checkbox", { name: "It needs a key" }),
    ).toBeChecked();
    await waitFor(() => expect(keyBox()).toHaveFocus());
    // Its box is outside Advanced, which stays closed.
    expect(form().getByText("Advanced").closest("details")).not.toHaveAttribute(
      "open",
    );
    expect(fake.writes.some((write) => write.fields)).toBe(false);
  });

  it("still says the key was refused for a route that has one", async () => {
    const fake = fakeRoutes({
      routes: [route("local")],
      secrets: ["secrets/local"],
      probes: { local: REFUSED },
    });
    showModels(fake.api, router);
    const dialog = await check();
    expect(
      within(dialog.getByRole("region", { name: "Check result" })).getByText(
        "The check failed. The server refused the route’s key.",
      ),
    ).toBeVisible();
    expect(dialog.queryByRole("button", { name: "Add a key" })).toBeNull();
  });
});

// Save with a key typed into Paste key said "Choose the secret that holds the key", or saved past the typed key.
describe("WEB-U-793 Save asks about a key that is typed and not stored", () => {
  const ASKS = "The key you typed isn't stored yet.";
  async function typed(key_ref: string | null) {
    const fake = fakeRoutes({
      routes: [route("local", { auth: { kind: "bearer" }, key_ref })],
      secrets: key_ref ? [key_ref] : [],
    });
    showModels(fake.api, router);
    await openEdit();
    press(key_ref ? "Replace key" : "Paste key");
    type(KEY);
    press("Save");
    expect(form().getByRole("alert")).toHaveTextContent(ASKS);
    expect(fake.writes).toEqual([]);
    expect(fake.secretWrites).toEqual([]);
    return fake;
  }

  it("stores it and saves the route in one step", async () => {
    const fake = await typed(null);
    const both = form().getByRole("button", { name: "Store key and save" });
    expect(both).toHaveFocus();
    // With no key to fall back on, the route can't be saved without this one.
    expect(
      form().queryByRole("button", { name: "Save without it" }),
    ).toBeNull();
    fireEvent.click(both);
    expect(await screen.findByText("Saved route Local model.")).toBeVisible();
    expect(fake.secretWrites).toEqual([{ name: "local-key", value: KEY }]);
    expect(fake.writes).toHaveLength(1);
    expect(fake.writes[0]?.fields?.key_ref).toBe("secrets/local-key");
  });

  it("saves without it, with the key the route has", async () => {
    const fake = await typed("secrets/local");
    press("Save without it");
    expect(await screen.findByText("Saved route Local model.")).toBeVisible();
    expect(fake.secretWrites).toEqual([]);
    expect(fake.writes[0]?.fields?.key_ref).toBe("secrets/local");
  });

  it("takes the question back when the key is changed or the panel closed", async () => {
    const fake = await typed("secrets/local");
    type(`${KEY}-2`);
    await waitFor(() => expect(form().queryByText(ASKS)).toBeNull());
    expect(form().getByRole("button", { name: "Store key" })).toBeVisible();
    press("Save");
    expect(form().getByText(ASKS)).toBeVisible();
    fireEvent.click(
      within(form().getByRole("group", { name: "Paste a key" })).getByRole(
        "button",
        { name: "Cancel" },
      ),
    );
    await waitFor(() => expect(form().queryByText(ASKS)).toBeNull());
    press("Save");
    expect(await screen.findByText("Saved route Local model.")).toBeVisible();
    expect(fake.secretWrites).toEqual([]);
  });

  it("keeps the question, and saves nothing, when the key's name is taken", async () => {
    const fake = fakeRoutes({
      routes: [route("local", { key_ref: "secrets/local-key" })],
      secrets: ["secrets/local-key"],
    });
    showModels(fake.api, router);
    await openEdit();
    press("Replace key");
    type(KEY);
    press("Save");
    press("Store key and save");
    expect(
      await form().findByText(/A shared key named local-key already exists/),
    ).toBeVisible();
    expect(form().getByText(ASKS)).toBeVisible();
    expect(fake.writes).toEqual([]);
  });
});
