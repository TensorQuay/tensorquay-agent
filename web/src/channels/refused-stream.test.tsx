import {
  focusManager,
  QueryClient,
  QueryClientProvider,
} from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import {
  channel,
  fakeChannels,
  type FakeStream,
  member,
  message,
} from "../test/channels";

import { ChannelPage } from "./ChannelPage";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn() }),
  usePathname: () => "/channels/x",
}));

const RELEASE = channel("release", { role: "member", member_count: 2 });
const CODER = member("conversation", "Coder", { owner_name: "alice" });
const MISSING = "This channel doesn't exist, or you can't see it.";

/** The channel page, following its log; what the gateway answers when the page asks for the channel again is `refusal`. */
async function following() {
  const fake = fakeChannels({
    channels: [RELEASE],
    members: { [RELEASE.id]: [CODER, member("user", "Ana")] },
    messages: {
      [RELEASE.id]: [message(1, CODER, { type: "text", text: "Starting." })],
    },
  });
  const gateway: { refusal: ApiError | null } = { refusal: null };
  const asked = vi.fn();
  const api = {
    ...fake.api,
    channel: (id: string, signal?: AbortSignal) => {
      asked();
      return gateway.refusal
        ? Promise.reject(gateway.refusal)
        : fake.api.channel(id, signal);
    },
  };
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["session"], {
    id: "0195d8c0-0000-7000-8000-000000000001",
    email: "ana@example.invalid",
    role: "member",
  });
  render(
    <QueryClientProvider client={cache}>
      <ChannelPage id={RELEASE.id} api={api} />
    </QueryClientProvider>,
  );
  await screen.findByText("Starting.");
  await vi.waitFor(() => expect(fake.streams).toHaveLength(1));
  asked.mockClear();
  return { fake, gateway, asked, stream: fake.streams[0] as FakeStream };
}
const later = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
});
afterEach(() => {
  focusManager.setFocused(undefined);
  vi.useRealTimers();
});

// WEB-U-635: the browser gives a stream up when the gateway refuses it, and can't say why: the page asks for the channel.
describe("WEB-U-635 a channel's stream that is refused", () => {
  it("says the channel isn't there for someone taken out of it, and stops trying", async () => {
    const { fake, gateway, stream } = await following();
    gateway.refusal = new ApiError(404, "not_found", "refused");
    act(() => stream.fail());
    expect(await screen.findByText(MISSING)).toBeVisible();
    expect(screen.queryByText("Starting.")).toBeNull();
    await later(30_000);
    expect(fake.streams).toHaveLength(1);
  });

  it("asks at once, so someone signed out is sent to sign in", async () => {
    const { gateway, asked, stream } = await following();
    gateway.refusal = new ApiError(401, "unauthorized", "refused");
    act(() => stream.fail());
    await later(0);
    // The client sends any 401 to sign-in (transport.test.ts); here, that the page asks.
    expect(asked).toHaveBeenCalledTimes(1);
  });

  it("follows again, from the last message, once they are back in it", async () => {
    const { fake, gateway, stream } = await following();
    gateway.refusal = new ApiError(404, "not_found", "refused");
    act(() => stream.fail());
    await screen.findByText(MISSING);
    gateway.refusal = null;
    act(() => {
      focusManager.setFocused(false);
      focusManager.setFocused(true);
    });
    expect(await screen.findByText("Starting.")).toBeVisible();
    await vi.waitFor(() => expect(fake.streams).toHaveLength(2));
    expect(fake.streams[1]?.after).toBe(1);
  });

  it("stays away while the gateway can't answer after that, and is back once they are in it", async () => {
    const { gateway, asked, stream } = await following();
    const look = () =>
      act(() => {
        focusManager.setFocused(false);
        focusManager.setFocused(true);
      });
    gateway.refusal = new ApiError(404, "not_found", "refused");
    act(() => stream.fail());
    await screen.findByText(MISSING);
    asked.mockClear();
    gateway.refusal = new ApiError(503, "store_unavailable", "refused");
    look();
    await vi.waitFor(() => expect(asked).toHaveBeenCalled());
    await later(100);
    expect(screen.queryByText("Starting.")).toBeNull();
    expect(screen.getByText(MISSING)).toBeVisible();
    gateway.refusal = null;
    look();
    expect(await screen.findByText("Starting.")).toBeVisible();
  });

  it("gives back what was being written, once they are back in it", async () => {
    const { gateway, stream } = await following();
    const box = () => screen.getByRole("textbox", { name: /message/i });
    fireEvent.change(box(), { target: { value: "Half a thought" } });
    gateway.refusal = new ApiError(404, "not_found", "refused");
    act(() => stream.fail());
    await screen.findByText(MISSING);
    expect(screen.queryByRole("textbox")).toBeNull();
    gateway.refusal = null;
    act(() => {
      focusManager.setFocused(false);
      focusManager.setFocused(true);
    });
    await screen.findByText("Starting.");
    await vi.waitFor(() => expect(box()).toHaveValue("Half a thought"));
  });

  it("keeps the page and what is being written while the gateway is away, and opens the stream again", async () => {
    const { fake, gateway, stream } = await following();
    const box = screen.getByRole("textbox", { name: /message/i });
    fireEvent.change(box, { target: { value: "Half a thought" } });
    gateway.refusal = new ApiError(503, "store_unavailable", "refused");
    act(() => stream.fail());
    await later(6_000);
    expect(screen.getByText("Starting.")).toBeVisible();
    expect(screen.getByRole("textbox", { name: /message/i })).toHaveValue(
      "Half a thought",
    );
    expect(fake.streams).toHaveLength(2);
    expect(fake.streams[1]?.after).toBe(1);
  });
});
