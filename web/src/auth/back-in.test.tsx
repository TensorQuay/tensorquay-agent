import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { AuthForm } from "./AuthForm";
import { leaveAddress, waitingAddress } from "./reset-address";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ replace: vi.fn() }),
}));
beforeEach(() => {
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValue(Response.json({ required: false })),
  );
});
afterEach(() => {
  window.sessionStorage.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});
const show = (mode: "login" | "setup" = "login", strict = false) => {
  const form = (
    <QueryClientProvider client={new QueryClient()}>
      <AuthForm mode={mode} />
    </QueryClientProvider>
  );
  return render(strict ? <StrictMode>{form}</StrictMode> : form);
};
const password = () => screen.getByLabelText<HTMLInputElement>("Password");
const email = () => screen.getByLabelText<HTMLInputElement>("Email");
const selected = () =>
  password().value.slice(
    password().selectionStart ?? 0,
    password().selectionEnd ?? 0,
  );
/** What a password manager does: the value changes without the focus. */
const fill = (value: string) =>
  fireEvent.change(password(), { target: { value } });

// TEST: WEB-U-789
// The Product Owner was locked out on 25 Dec 2026: typed into a password the browser had filled in, the right one became
// a mix of both.
describe("WEB-U-789 what is typed replaces the password the browser filled in", () => {
  it("selects it at the first focus, once, and holds the release of that click", () => {
    show();
    fill("saved-old-password");
    fireEvent.mouseDown(password());
    password().focus();
    expect(selected()).toBe("saved-old-password");
    expect(fireEvent.mouseUp(password())).toBe(false);
    // From then on it is a field like any other.
    password().blur();
    password().setSelectionRange(3, 3);
    fireEvent.mouseDown(password());
    password().focus();
    expect(selected()).toBe("");
    expect(fireEvent.mouseUp(password())).toBe(true);
  });

  it("selects it by the keyboard too, and holds no later click", () => {
    show();
    fill("saved-old-password");
    password().focus();
    expect(selected()).toBe("saved-old-password");
    expect(fireEvent.mouseUp(password())).toBe(true);
  });

  it("never selects what the person typed", () => {
    show();
    password().focus();
    fill("typed by hand");
    password().blur();
    password().setSelectionRange(0, 0);
    password().focus();
    expect(selected()).toBe("");
  });

  it("never selects it either when the field had the focus before the page was live", () => {
    show();
    // The page's scripts came after the focus: they never heard of it.
    const unheard = (event: Event) => event.stopImmediatePropagation();
    window.addEventListener("focusin", unheard, true);
    password().focus();
    window.removeEventListener("focusin", unheard, true);
    fill("typed by hand");
    password().blur();
    password().setSelectionRange(0, 0);
    password().focus();
    expect(selected()).toBe("");
  });

  it("leaves the first setup's new password alone", () => {
    show("setup");
    fill("a new password here");
    password().setSelectionRange(0, 0);
    password().focus();
    expect(selected()).toBe("");
  });
});

// TEST: WEB-U-790
describe("WEB-U-790 after a reset the sign-in page knows whose password it is", () => {
  it.each([false, true])(
    "shows the address handed over, once, with the cursor in an empty password (strict %s)",
    async (strict) => {
      leaveAddress("colleague@example.invalid");
      const first = show("login", strict);
      expect(email()).toHaveValue("colleague@example.invalid");
      expect(password()).toHaveValue("");
      await waitFor(() => expect(password()).toHaveFocus());
      expect(waitingAddress()).toBeNull();
      first.unmount();
      show("login", strict);
      expect(email()).toHaveValue("");
      expect(password()).not.toHaveFocus();
    },
  );

  it("starts empty when the browser keeps nothing", () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    leaveAddress("colleague@example.invalid");
    show();
    expect(email()).toHaveValue("");
  });

  it("is named as password managers look for it", () => {
    show();
    expect(email()).toHaveAttribute("autocomplete", "username");
  });
});
