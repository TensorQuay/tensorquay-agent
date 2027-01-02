import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { showModels } from "../test/models-app";
import { choose, chosen, picker } from "../test/picker";
import { fakeRoutes, probeResult, route } from "../test/routes";

import type { ProbeResult, RouteItem } from "./admin/routes";
import { toDraft } from "./route-copy";
import { applyPreset } from "./RouteAdvanced";
import { RouteCheck } from "./RouteCheck";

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

const OFF =
  "This route doesn't ask for caching: unless the server keeps a task's input by itself, each step pays for the whole history again.";
const REFUSED =
  "The server refused the cache control blocks. Set Caching to None for this route.";
const BUTTON = "Edit the route with this setting";

const refusal = (excerpt: string, status = 400): ProbeResult =>
  probeResult("failed", {
    ok: false,
    failure: { code: "upstream_error", status, excerpt },
  });

/** Checks a route with these settings, and what the page offers then. */
async function check(
  settings: Partial<Pick<RouteItem, "protocol" | "cache_hint" | "extra_body">>,
  result = probeResult("verified"),
  keyless = false,
) {
  cleanup();
  const item = { ...route("kept"), ...settings };
  const fake = fakeRoutes({ routes: [item], probes: { kept: result } });
  const onSuggest = vi.fn();
  render(
    <RouteCheck
      name="kept"
      protocol={item.protocol}
      caching={item}
      keyless={keyless}
      api={fake.api}
      onClose={vi.fn()}
      onSuggest={onSuggest}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "Run check" }));
  const shown = await screen.findByRole("region", { name: "Check result" });
  const heard = screen
    .getAllByRole("status")
    .map((line) => line.textContent)
    .find((text) => text?.startsWith("Check finished:"));
  return { shown, heard, onSuggest };
}

// Found on 1 Jan 2027 with two real models: a stored Messages route without the marks paid for its history at every step, and
// nothing on the page said so.
describe("WEB-U-965 a Messages route without caching is told so by its check", () => {
  afterEach(cleanup);

  it.each(["none", "prefix"] as const)(
    "WEB-U-965 offers the blocks where Caching is %s",
    async (cache_hint) => {
      const { shown, heard, onSuggest } = await check({
        protocol: "anthropic_messages",
        cache_hint,
      });
      expect(within(shown).getByText(OFF)).toBeVisible();
      expect(heard).toBe(
        `Check finished: Verified: this route works for tasks. ${OFF}`,
      );
      fireEvent.click(within(shown).getByRole("button", { name: BUTTON }));
      expect(onSuggest).toHaveBeenCalledExactlyOnceWith({
        field: "cache_hint",
        value: "anthropic_cache_control",
      });
    },
  );

  it("WEB-U-965 says nothing where there is nothing to gain or to know", async () => {
    const messages = { protocol: "anthropic_messages" as const };
    const off = { ...messages, cache_hint: "none" as const };
    for (const { shown } of [
      await check({ ...messages, cache_hint: "anthropic_cache_control" }),
      await check({ protocol: "openai_chat", cache_hint: "none" }),
      await check({ protocol: "openai_responses", cache_hint: "none" }),
      // The check failed: that comes first.
      await check(off, refusal("overloaded", 529)),
      // Nobody bills a server without a key.
      await check(off, probeResult("verified"), true),
      // It asks in its own extra body.
      await check({
        ...off,
        extra_body: { cache_control: { type: "ephemeral" } },
      }),
    ]) {
      expect(shown).not.toHaveTextContent("caching");
      expect(within(shown).queryByRole("button", { name: BUTTON })).toBeNull();
    }
  });

  it("WEB-U-965 a server that refuses the blocks: the next check says so and leads back", async () => {
    const asks = {
      protocol: "anthropic_messages" as const,
      cache_hint: "anthropic_cache_control" as const,
    };
    const words = "messages.0.content.0.cache_control: Extra inputs";
    for (const status of [400, 422]) {
      const { shown, heard, onSuggest } = await check(
        asks,
        refusal(words, status),
      );
      expect(within(shown).getByText(REFUSED)).toBeVisible();
      expect(heard).toBe(
        `Check finished: The check failed. The server returned an error. ${REFUSED}`,
      );
      fireEvent.click(within(shown).getByRole("button", { name: BUTTON }));
      expect(onSuggest).toHaveBeenCalledExactlyOnceWith({
        field: "cache_hint",
        value: "none",
      });
    }
    // Another trouble, or blocks that the route never sent, isn't put down to them.
    for (const { shown } of [
      await check(asks, refusal("max_tokens is too large")),
      await check(asks, refusal(words, 500)),
      await check({ ...asks, cache_hint: "none" }, refusal(words)),
    ])
      expect(shown).not.toHaveTextContent(REFUSED);
  });

  it("WEB-U-965 takes only the two values a check offers", () => {
    const draft = toDraft("kept", route("kept"));
    const on = applyPreset(draft, {
      field: "cache_hint",
      value: "anthropic_cache_control",
    });
    expect(on.cache_hint).toBe("anthropic_cache_control");
    const back = applyPreset(on, { field: "cache_hint", value: "none" });
    expect(back.cache_hint).toBe("none");
    expect(applyPreset(draft, { field: "cache_hint", value: "x" })).toBe(draft);
  });

  it("WEB-U-965 goes there and back: filled in, saved, checked, refused, set back", async () => {
    const item = {
      ...route("kept"),
      protocol: "anthropic_messages" as const,
      cache_hint: "none" as const,
    };
    const probes: Record<string, ProbeResult> = {};
    const fake = fakeRoutes({
      routes: [item],
      probes,
      secrets: [item.key_ref ?? ""],
    });
    showModels(fake.api, router);
    await screen.findByRole("table", { name: "Model routes" });
    fireEvent.click(
      screen.getByRole("button", { name: /^More actions for route/ }),
    );
    fireEvent.click(screen.getByRole("menuitem", { name: /^Check route/ }));
    /** Runs the open check, takes its offer, and gives the form it leads to. */
    const follow = async () => {
      fireEvent.click(screen.getByRole("button", { name: "Run check" }));
      fireEvent.click(await screen.findByRole("button", { name: BUTTON }));
      await screen.findByRole("heading", { name: /^Edit route/ });
      const form = screen
        .getByRole("group", { name: "Save or cancel" })
        .closest("form");
      if (!form) throw new Error("The page is a form");
      return form;
    };
    const on = await follow();
    expect(chosen("Caching", on)).toBe("Cache control blocks");
    await waitFor(() => expect(picker("Caching", on)).toHaveFocus());
    const note = within(on).getByText(
      "Changed Caching to Cache control blocks. Save the route, then check it again. If that check fails, set Caching back to None.",
    );
    expect(note).toBeVisible();
    expect(note.closest("section")).toBe(
      picker("Caching", on).closest("section"),
    );
    // Nothing is saved without the person, and the note goes with another choice of theirs.
    expect(fake.writes.filter((write) => write.fields)).toEqual([]);
    choose("Caching", "Prefix", on);
    expect(within(on).queryByText(/^Changed Caching/)).toBeNull();
    choose("Caching", "Cache control blocks", on);
    fireEvent.click(within(on).getByRole("button", { name: "Save" }));
    probes["kept"] = refusal("cache_control: Extra inputs are not permitted");
    fireEvent.click(await screen.findByRole("button", { name: /^Check / }));
    const off = await follow();
    expect(chosen("Caching", off)).toBe("None");
    expect(
      within(off).getByText(
        "Changed Caching to None. Save the route, then check it again.",
      ),
    ).toBeVisible();
    fireEvent.click(within(off).getByRole("button", { name: "Save" }));
    await screen.findByRole("table", { name: "Model routes" });
    expect(
      fake.writes.flatMap((write) => write.fields?.cache_hint ?? []),
    ).toEqual(["anthropic_cache_control", "none"]);
  });

  it("WEB-U-965 a check opened before the list was read again goes by the route as it was saved", async () => {
    const before = {
      ...route("kept"),
      protocol: "anthropic_messages" as const,
      cache_hint: "none" as const,
    };
    const fake = fakeRoutes({
      routes: [before],
      secrets: [before.key_ref ?? ""],
    });
    const read = fake.api.routes.bind(fake.api);
    let arrives = () => {};
    const api = {
      ...fake.api,
      routes: async (signal?: AbortSignal) => {
        const list = await read(signal);
        if (list.items[0]?.cache_hint !== "none")
          await new Promise<void>((done) => (arrives = done));
        return list;
      },
    };
    showModels(api, router);
    await screen.findByRole("table", { name: "Model routes" });
    fireEvent.click(screen.getByRole("link", { name: /^Edit route/ }));
    await screen.findByRole("heading", { name: /^Edit route/ });
    const form = screen
      .getByRole("group", { name: "Save or cancel" })
      .closest("form");
    if (!form) throw new Error("The page is a form");
    fireEvent.click(within(form).getByText("Advanced"));
    choose("Caching", "Cache control blocks", form);
    fireEvent.click(within(form).getByRole("button", { name: "Save" }));
    fireEvent.click(await screen.findByRole("button", { name: /^Check / }));
    act(() => arrives());
    await act(() => new Promise((done) => setTimeout(done, 20)));
    fireEvent.click(screen.getByRole("button", { name: "Run check" }));
    const shown = await screen.findByRole("region", { name: "Check result" });
    expect(shown).toHaveTextContent("Verified");
    expect(shown).not.toHaveTextContent(OFF);
  });
});
