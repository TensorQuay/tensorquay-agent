import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
} from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { AccountActions } from "../auth/AccountActions";
import { AuthForm } from "../auth/AuthForm";
import { useRenameTask } from "../conversations/rename-task";
import { useFirstMessage } from "../conversations/use-first-message";
import { JoinForm } from "../join/JoinForm";
import type { Conversation } from "../protocol/generated/api";
import { conversationId } from "../test/frames";
import { LIMITS } from "../test/user";
import { emptyTranscript } from "../transcript/reducer";
import { unanswered } from "../transcript/unanswered";
import { useActions } from "../transcript/use-actions";
import { Toast } from "../ui/Toast";
import { toastStore } from "../ui/toast-store";

import { timeZone } from "./time-zone";

const push = vi.fn();
const replace = vi.fn();
vi.mock("next/navigation", () => ({ useRouter: () => ({ push, replace }) }));

const conversation: Conversation = {
  id: conversationId,
  owner_id: conversationId,
  title: "Workspace review",
  model_route: "local",
  template: "workstation",
  pinned: false,
  title_source: "message",
  backend: "docker",
  state: "active",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  last_activity_at: "2026-01-01T00:00:00Z",
  workspace_id: conversationId,
  mcp_servers: [],
  connectors: [],
  team: null,
};
/** The gateway's acceptance; a message's also names the message. */
const accepted = (path = "") =>
  Response.json(
    {
      accepted: true,
      conversation_id: conversationId,
      ...(path.endsWith("/messages") ? { message_id: "7", held: false } : {}),
    },
    { status: 202 },
  );
const refused = (status: number, code: string) => () =>
  Response.json(
    { error: { code, message: "Refused.", retryable: false } },
    { status },
  );
type Call = {
  path: string;
  init: RequestInit;
  key: string | null;
  answer: (response: Response) => void;
  fail: () => void;
};
/** A server that answers when the test says so, and hears, as a real one does, when its caller has gone. */
let calls: Call[];
function call(at: number): Call {
  const one = calls[at];
  if (!one) throw new Error(`There is no request ${String(at)}`);
  return one;
}
const cancelled = (one: Call) => one.init.signal?.aborted === true;
const running = {
  ...emptyTranscript(),
  sandbox: "ready" as const,
  run: { ...emptyTranscript().run, id: "r-1", status: "running" as const },
};
const ready = { ...emptyTranscript(), sandbox: "ready" as const };
const task = (transcript: typeof running | typeof ready) =>
  renderHook(() => useActions(conversationId, transcript));
const settle = () =>
  act(async () => new Promise((done) => setTimeout(done, 20)));
const toasts = () => toastStore.snapshot().map((toast) => toast.message);

beforeEach(() => {
  calls = [];
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof globalThis.fetch>(
      (input, init = {}) =>
        new Promise((resolve, reject) => {
          const path = typeof input === "string" ? input : "";
          const fail = () => reject(new TypeError("Failed to fetch"));
          init.signal?.addEventListener("abort", () =>
            reject(new DOMException("Aborted", "AbortError")),
          );
          const key = new Headers(init.headers).get("idempotency-key");
          calls.push({ path, init, key, answer: resolve, fail });
        }),
    ),
  );
});
afterEach(() => {
  for (const toast of toastStore.snapshot()) toastStore.dismiss(toast.id);
  unanswered.clear();
  vi.unstubAllGlobals();
  push.mockReset();
  replace.mockReset();
  window.history.replaceState(null, "", "/");
});

// What a person asked for goes on when they leave the page (WEB-E2E-186 in a browser).
describe("WEB-U-625 leaving a page cancels nothing that was asked for", () => {
  it.each([
    ["Stop", "/cancel", "stop"],
    ["Stop and send now", "/send-now", "sendNow"],
  ] as const)("%s reaches the gateway", async (_, path, press) => {
    const page = task(running);
    act(() => void page.result.current[press]());
    expect(call(0).path).toContain(path);
    page.unmount();
    await settle();
    expect(cancelled(call(0))).toBe(false);
    await act(async () =>
      Promise.resolve(call(0).answer(accepted(call(0).path))),
    );
    await settle();
    expect(toasts()).toEqual([]);
  });

  it("a message reaches the gateway", async () => {
    const page = task(ready);
    act(() => void page.result.current.send("Order 12 oak chairs"));
    page.unmount();
    await settle();
    expect(cancelled(call(0))).toBe(false);
  });

  it("New task goes on to its message, and leaves the reader where they are", async () => {
    const cache = new QueryClient();
    const refresh = vi.spyOn(cache, "invalidateQueries");
    const page = renderHook(() => useFirstMessage("local", "workstation"), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={cache}>{children}</QueryClientProvider>
      ),
    });
    act(() => void page.result.current.send("Order 12 oak chairs"));
    page.unmount();
    await act(async () =>
      Promise.resolve(
        call(0).answer(Response.json(conversation, { status: 201 })),
      ),
    );
    await waitFor(() => expect(calls).toHaveLength(2));
    expect(call(1).path).toContain("/messages");
    await act(async () =>
      Promise.resolve(call(1).answer(accepted(call(1).path))),
    );
    await waitFor(() =>
      expect(refresh).toHaveBeenCalledWith({ queryKey: ["conversations"] }),
    );
    await settle();
    expect(push).not.toHaveBeenCalled();
  });

  it("New task still opens for a reader who stayed, also when React mounts the page twice", async () => {
    const page = renderHook(() => useFirstMessage("local", "workstation"), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={new QueryClient()}>
          {children}
        </QueryClientProvider>
      ),
      reactStrictMode: true,
    });
    act(() => void page.result.current.send("Order 12 oak chairs"));
    await act(async () =>
      Promise.resolve(
        call(0).answer(Response.json(conversation, { status: 201 })),
      ),
    );
    await waitFor(() => expect(calls).toHaveLength(2));
    await act(async () =>
      Promise.resolve(call(1).answer(accepted(call(1).path))),
    );
    await waitFor(() => expect(push).toHaveBeenCalledOnce());
  });

  it("a rename refreshes the list and never says that it failed", async () => {
    const cache = new QueryClient();
    const refresh = vi.spyOn(cache, "invalidateQueries");
    const page = renderHook(() => useRenameTask(conversation), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={cache}>{children}</QueryClientProvider>
      ),
    });
    act(() => void page.result.current("Oak chairs"));
    page.unmount();
    await act(async () =>
      Promise.resolve(
        call(0).answer(Response.json({ ...conversation, title: "Oak chairs" })),
      ),
    );
    await waitFor(() =>
      expect(refresh).toHaveBeenCalledWith({ queryKey: ["conversations"] }),
    );
    expect(toasts()).toEqual([]);
  });
});

describe("WEB-U-625 a Stop that fails after its person left is said where they are", () => {
  it.each([
    ["stop", "Stop", "a refusal"],
    // The waiting block's one button (design note waiting-messages): the notice names it as the person pressed it.
    ["sendNow", "Stop and send now", "a refusal"],
    ["stop", "Stop", "a lost connection"],
  ] as const)("%s: %s after %s", async (press, name, how) => {
    const page = task(running);
    act(() => void page.result.current[press]());
    await settle();
    page.unmount();
    if (how === "a refusal") call(0).answer(refused(500, "internal")());
    else {
      call(0).fail();
      await waitFor(() => expect(calls).toHaveLength(2));
      call(1).fail();
    }
    await waitFor(() => expect(toasts()).toHaveLength(1));
    expect(toasts()[0]).toContain(name);
    render(<Toast />);
    expect(screen.getByRole("alert")).toHaveTextContent(name);
    const link = screen.getByRole("link", { name: "Open task" });
    expect(link).toHaveAttribute("href", `/c/${conversationId}`);
    fireEvent.click(link);
    expect(toasts()).toEqual([]);
  });

  it("says nothing of it to a reader who stayed, whose page says it", async () => {
    const page = task(running);
    act(() => void page.result.current.stop());
    call(0).answer(refused(500, "internal")());
    await waitFor(() => expect(page.result.current.error).not.toBeNull());
    await settle();
    expect(toasts()).toEqual([]);
  });

  it.each([
    ["a session that ended", "/c/1", 401],
    ["a person whose task is deleted", "/c/1", 404],
    ["a person on the sign-in page", "/login", 500],
  ])("says nothing to %s", async (_, path, status) => {
    const page = task(running);
    act(() => void page.result.current.stop());
    page.unmount();
    window.history.replaceState(null, "", path);
    call(0).answer(refused(status, "unauthorized")());
    await settle();
    expect(toasts()).toEqual([]);
  });
});

describe("WEB-U-625 one message keeps one key until its answer is clear", () => {
  const send = async (text: string, files: string[] = []) => {
    const page = task(ready);
    act(() => void page.result.current.send(text, files));
    await settle();
    page.unmount();
    return call(calls.length - 1);
  };
  /** Each test's texts are its own: what stays open is remembered by the tab. */
  it("the same text after coming back is the same message while its fate is unknown", async () => {
    const first = await send("Still on its way");
    const again = await send("Still on its way");
    expect(again.key).toBe(first.key);
    expect((await send("Another one")).key).not.toBe(first.key);
    again.answer(accepted(again.path));
    first.answer(accepted(first.path));
    await settle();
  });

  it.each([
    ["accepted", accepted],
    ["refused", refused(409, "workspace_not_ready")],
  ])("“Yes” again after “Yes” was %s is a new message", async (_, answer) => {
    const first = await send("Yes");
    first.answer(answer(first.path));
    await settle();
    const second = await send("Yes");
    expect(second.key).not.toBe(first.key);
    second.answer(accepted(second.path));
    await settle();
  });

  it("another text's answer leaves the first its key", async () => {
    const first = await send("The first one");
    const second = await send("The second one");
    first.answer(accepted(first.path));
    await settle();
    expect((await send("The second one")).key).toBe(second.key);
    for (const one of calls.slice(1)) one.answer(accepted(one.path));
    await settle();
  });

  it("keeps the key after a server's error, which may come after the message was stored", async () => {
    const first = await send("Perhaps stored");
    first.answer(refused(502, "internal")());
    await settle();
    const again = await send("Perhaps stored");
    expect(again.key).toBe(first.key);
    again.answer(accepted(again.path));
    await settle();
  });
});

describe("WEB-U-625 a reload or a closed tab lets a message, Stop and Send now finish", () => {
  // What stands around the text in the body: its own quotes, and the person's time zone (WEB-U-720).
  const around = JSON.stringify({ text: "", time_zone: timeZone() }).length;
  it.each([
    ["8,000 characters of body", "x".repeat(8000 - around), true],
    ["8,001", "x".repeat(8001 - around), false],
    [
      "4,000 line breaks, two characters each in the body",
      "\n".repeat(4000),
      false,
    ],
  ])("a message of %s", async (_, text, keepalive) => {
    const page = task(ready);
    act(() => void page.result.current.send(text));
    expect(call(0).init.keepalive ?? false).toBe(keepalive);
    call(0).answer(accepted(call(0).path));
    await settle();
    page.unmount();
  });

  it.each(["stop", "sendNow"] as const)("%s", (press) => {
    const page = task(running);
    act(() => void page.result.current[press]());
    expect(call(0).init.keepalive).toBe(true);
  });

  it("sends it again without, with the same key, when the browser has no room for another", async () => {
    const page = task(ready);
    act(() => void page.result.current.send("No room"));
    call(0).fail();
    await waitFor(() => expect(calls).toHaveLength(2));
    expect(call(1).init.keepalive ?? false).toBe(false);
    expect(call(1).key).toBe(call(0).key);
    expect(call(1).init.body).toBe(call(0).init.body);
    await act(async () =>
      Promise.resolve(call(1).answer(accepted(call(1).path))),
    );
    await settle();
    expect(page.result.current.error).toBeNull();
  });

  it("asks no third time", async () => {
    const page = task(ready);
    act(() => void page.result.current.send("No line"));
    call(0).fail();
    await waitFor(() => expect(calls).toHaveLength(2));
    call(1).fail();
    await waitFor(() =>
      expect(page.result.current.error).toMatchObject({ code: "network" }),
    );
    expect(calls).toHaveLength(2);
  });
});

describe("WEB-U-625 a message without an answer isn't kept for the next person", () => {
  it.each(["signing out", "signing in", "joining"])("%s", async (how) => {
    const first = task(ready);
    act(() => void first.result.current.send("A private question"));
    await settle();
    first.unmount();
    expect(unanswered.size).toBe(1);
    const enter = (label: string, value: string) =>
      fireEvent.change(screen.getByLabelText(label), { target: { value } });
    const press = (role: string, name: string) =>
      fireEvent.click(screen.getByRole(role, { name }));
    const cache = new QueryClient();
    if (how === "signing out")
      cache.setQueryData(["session"], {
        id: conversationId,
        email: "member@example.invalid",
        role: "member",
      });
    render(
      <QueryClientProvider client={cache}>
        {how === "signing out" ? (
          <AccountActions onClose={() => undefined} />
        ) : how === "signing in" ? (
          <AuthForm mode="login" />
        ) : (
          <JoinForm token="synthetic-invitation-token" />
        )}
      </QueryClientProvider>,
    );
    if (how === "signing out") press("menuitem", "Sign out");
    else {
      await settle();
      const invitee = {
        email: "new@example.invalid",
        role: "member",
        expires_at: "2099-01-08T00:00:00Z",
      };
      if (how === "joining")
        call(calls.length - 1).answer(Response.json(invitee));
      else enter("Email", "new@example.invalid");
      await waitFor(() => screen.getByLabelText("Password"));
      enter("Password", "synthetic-joining-password");
      press("button", how === "joining" ? "Join" : "Sign in");
    }
    await settle();
    call(calls.length - 1).answer(
      how === "signing out"
        ? new Response(null, { status: 204 })
        : Response.json({
            id: "0195d8c0-0000-7000-8000-000000000003",
            email: "new@example.invalid",
            role: "member",
            internet: "none",
            limits: LIMITS,
            features: { agent_teams: false },
          }),
    );
    await waitFor(() => expect(replace).toHaveBeenCalled());
    expect(unanswered.size).toBe(0);
  });
});
