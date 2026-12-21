import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

import type { EgressPreset } from "./admin/egress";
import { EgressPresets, PRESETS_KEY } from "./EgressPresets";
import type { Section } from "./route-form-fields";
import { Fallbacks } from "./RouteAdvanced";

/** Presses `button` with the focus on it, as a keyboard does. */
function pressFocused(button: HTMLElement) {
  button.focus();
  fireEvent.click(button);
}

// TEST: WEB-U-596
describe("WEB-U-596 removing a fallback model hands the focus on", () => {
  function Chosen() {
    const [fallbacks, setFallbacks] = useState(["alpha", "beta", "gamma"]);
    const section = {
      draft: { fallbacks },
      set: (change: { fallbacks?: string[] }) =>
        setFallbacks(change.fallbacks ?? fallbacks),
      problems: {},
      switchProtocol: () => {},
      roleReset: false,
    } as unknown as Section;
    return (
      <>
        <Fallbacks
          {...section}
          names={["alpha", "beta", "gamma"]}
          labels={{}}
        />
        <button type="button">Elsewhere</button>
      </>
    );
  }
  const remove = (name: string) =>
    screen.getByRole("button", { name: `Remove fallback ${name}` });

  it("to the next one's Remove, then the previous one's, then the picker that adds one", () => {
    render(<Chosen />);
    pressFocused(remove("beta"));
    expect(remove("gamma")).toHaveFocus();
    pressFocused(remove("gamma"));
    expect(remove("alpha")).toHaveFocus();
    pressFocused(remove("alpha"));
    expect(
      screen.getByRole("button", { name: /^Add a fallback/ }),
    ).toHaveFocus();
  });

  it("removes nothing more for a key held down", () => {
    render(<Chosen />);
    expect(fireEvent.keyDown(remove("alpha"), { key: "Enter" })).toBe(true);
    expect(
      fireEvent.keyDown(remove("alpha"), { key: "Enter", repeat: true }),
    ).toBe(false);
  });

  it("leaves a focus that is elsewhere", () => {
    render(<Chosen />);
    const elsewhere = screen.getByRole("button", { name: "Elsewhere" });
    elsewhere.focus();
    fireEvent.click(remove("beta"));
    expect(elsewhere).toHaveFocus();
  });
});

// TEST: WEB-U-598
describe("WEB-U-598 a ready-made list's button that goes hands the focus to its other one", () => {
  function presets(applied: EgressPreset["applied"], unanswered = false) {
    let state = applied;
    const applying = vi.fn(() => {
      state = "all";
      return unanswered
        ? new Promise(() => {})
        : Promise.resolve({ added: [], kept: [] });
    });
    const removePreset = vi.fn(() => {
      state = "none";
      return Promise.resolve({ removed: [], kept: [] });
    });
    const cache = new QueryClient();
    const preset = (): EgressPreset =>
      ({
        id: "code_hosting",
        applied: state,
        rules: [],
      }) as unknown as EgressPreset;
    const api = {
      presets: () => Promise.resolve({ items: [preset()] }),
      applyPreset: applying,
      removePreset,
    } as unknown as Parameters<typeof EgressPresets>[0]["api"];
    render(
      <QueryClientProvider client={cache}>
        <EgressPresets
          api={api}
          onCustom={vi.fn()}
          onChanged={() =>
            void cache.invalidateQueries({ queryKey: PRESETS_KEY })
          }
        />
        <button type="button">Elsewhere</button>
      </QueryClientProvider>,
    );
    return { cache, applying, removePreset };
  }
  const add = () => screen.findByRole("button", { name: /^Add Code hosting/ });
  const remove = () =>
    screen.findByRole("button", { name: /^Remove Code hosting/ });

  it("Remove to Add, and Add to Remove", async () => {
    presets("all");
    pressFocused(await remove());
    expect(await add()).toHaveFocus();
    pressFocused(await add());
    expect(await remove()).toHaveFocus();
  });

  it("keeps Remove focusable while the list is being removed", async () => {
    const { removePreset: removing } = presets("partial");
    const button = await remove();
    pressFocused(button);
    expect(button).not.toBeDisabled();
    expect(button).toHaveAttribute("aria-disabled", "true");
    // Pressed again while it runs: nothing more is sent.
    fireEvent.click(button);
    expect(removing).toHaveBeenCalledOnce();
    await waitFor(() => expect(button).not.toBeInTheDocument());
    expect(await add()).toHaveFocus();
  });

  it("to Remove also when the lists are read again before Add is answered", async () => {
    const { cache, applying } = presets("none", true);
    pressFocused(await add());
    await waitFor(() => expect(applying).toHaveBeenCalledOnce());
    await act(() => cache.invalidateQueries({ queryKey: PRESETS_KEY }));
    expect(await remove()).toHaveFocus();
  });

  it("does nothing for a key held down, or the list would go on and off", async () => {
    presets("partial");
    for (const button of [await add(), await remove()]) {
      expect(fireEvent.keyDown(button, { key: "Enter" })).toBe(true);
      expect(fireEvent.keyDown(button, { key: "Enter", repeat: true })).toBe(
        false,
      );
    }
  });

  it("leaves a focus that is elsewhere", async () => {
    presets("all");
    const button = await remove();
    const elsewhere = screen.getByRole("button", { name: "Elsewhere" });
    elsewhere.focus();
    fireEvent.click(button);
    await add();
    expect(elsewhere).toHaveFocus();
  });
});
