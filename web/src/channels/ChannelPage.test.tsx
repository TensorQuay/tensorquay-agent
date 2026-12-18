import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import {
  channel,
  fakeChannels,
  FakeStream,
  member,
  message,
} from "../test/channels";
import { settleLazy } from "../test/lazy";

import { ChannelPage } from "./ChannelPage";
import type { ChannelsApi } from "./contract";

const router = vi.hoisted(() => ({ push: vi.fn() }));
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  usePathname: () => "/channels/x",
}));

const RELEASE = channel("release", {
  purpose: "Plan the 1.0 release",
  rule: "majority",
  role: "member",
  member_count: 2,
});
const CODER = member("conversation", "Coder", {
  owner_name: "alice",
  role: "lead",
});
const ME = member("user", "Ana", { role: "member" });

function show(
  api: ChannelsApi,
  id = RELEASE.id,
  viewer?: { id: string; role: "admin" | "member" },
) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  if (viewer)
    cache.setQueryData(["session"], {
      ...viewer,
      email: "viewer@example.invalid",
    });
  render(
    <QueryClientProvider client={cache}>
      <ChannelPage id={id} api={api} />
    </QueryClientProvider>,
  );
  return cache;
}

// ADR-0014: one channel's page: its bar, its log in order and the composer; posting adds to the log (WEB-U-063).
describe("WEB-U-063 the channel page", () => {
  it("shows the channel, its members' posts in order, and the composer", async () => {
    show(
      fakeChannels({
        channels: [RELEASE],
        members: { [RELEASE.id]: [CODER, ME] },
        messages: {
          [RELEASE.id]: [
            message(1, CODER, { type: "text", text: "Starting." }),
            message(2, ME, { type: "text", text: "Thanks." }),
          ],
        },
      }).api,
    );
    expect(
      await screen.findByRole("heading", { level: 1, name: "release" }),
    ).toBeVisible();
    const bar = screen.getByRole("region", { name: "Channel header" });
    // The header of 18.2 (WEB-U-519): the purpose under the name, and Members with its count.
    expect(within(bar).getByText("Plan the 1.0 release")).toBeVisible();
    expect(
      within(bar).getByRole("button", { name: "Members 2" }),
    ).toBeVisible();
    await settleLazy();
    const log = screen.getByRole("list", { name: "Channel log" });
    expect(
      within(log)
        .getAllByRole("article")
        .map((item) => item.getAttribute("aria-label")),
    ).toEqual(["#1 Coder · alice", "#2 Ana"]);
    expect(
      screen.getByRole("form", { name: "Post to the channel" }),
    ).toBeVisible();
  });

  // The title is usually taken from the purpose, so the header shows the purpose only when it says more.
  it("shows the purpose under the title only when it says more than the title", async () => {
    const same = channel("Get the release out", {
      purpose: "Get the release out.",
      role: "member",
    });
    const fake = fakeChannels({
      channels: [same],
      members: { [same.id]: [ME] },
      me: ME,
    });
    show(fake.api, same.id);
    const bar = await screen.findByRole("region", { name: "Channel header" });
    expect(
      within(bar).getByRole("heading", {
        level: 1,
        name: "Get the release out",
      }),
    ).toBeVisible();
    expect(within(bar).queryByText("Get the release out.")).toBeNull();
  });

  // WEB-U-250 (a pass over the pages before 17.0): a title cut from the purpose isn't followed by the purpose again.
  it("carries on from a title cut from the purpose, with the whole purpose in its tooltip", async () => {
    const purpose =
      "Plan the spring newsletter: agree the topics and who drafts each part.";
    const cut = channel(
      "Plan the spring newsletter: agree the topics and who drafts…",
      { purpose, role: "member" },
    );
    const fake = fakeChannels({
      channels: [cut],
      members: { [cut.id]: [ME] },
      me: ME,
    });
    show(fake.api, cut.id);
    const bar = await screen.findByRole("region", { name: "Channel header" });
    expect(within(bar).getByText("…each part.")).toHaveAttribute(
      "title",
      purpose,
    );
    expect(within(bar).queryByText(purpose)).toBeNull();
  });

  // WEB-U-063: a new channel's empty log gives a real first step, not a blank page.
  it("gives a new channel a first step: a suggested first message, with the message box focused", async () => {
    const fresh = channel("launch", {
      purpose: "Get the 1.0 release out by Friday.",
      role: "lead",
    });
    const fake = fakeChannels({
      channels: [fresh],
      members: { [fresh.id]: [ME] },
      me: ME,
    });
    show(fake.api, fresh.id);
    await settleLazy();
    const first = await screen.findByRole("region", {
      name: "Tell your agents what you need",
    });
    const form = screen.getByRole("form", { name: "Post to the channel" });
    const box = within(form).getByLabelText("Your message");
    expect(box).toHaveFocus();
    expect(first).toHaveTextContent("Get the 1.0 release out by Friday");
    // Posts wake the agents (decided on 21 Nov 2026): the card never says an agent sees posts only while its task runs.
    expect(first).toHaveTextContent(
      "People here see each post, and your post wakes the agents here.",
    );
    expect(first).not.toHaveTextContent("while its task runs");
    // The purpose's own full stop isn't doubled by the sentence around it.
    expect(first.textContent).not.toMatch(/\.\./);
    fireEvent.click(
      within(first).getByRole("button", { name: "Use this message" }),
    );
    // The box starts again from the suggestion, so the form is looked up afresh.
    const again = screen.getByRole("form", { name: "Post to the channel" });
    const box2 = within(again).getByLabelText("Your message");
    expect((box2 as HTMLTextAreaElement).value).toContain(
      "Get the 1.0 release out by Friday",
    );
    expect(box2).toHaveFocus();
    fireEvent.click(within(again).getByRole("button", { name: "Send" }));
    expect(await screen.findByRole("article", { name: /^#1 / })).toBeVisible();
    expect(
      screen.queryByRole("region", { name: "Tell your agents what you need" }),
    ).toBeNull();
  });

  it("gives no first step to a channel with posts, or to someone who can't post", async () => {
    const quiet = channel("quiet", { role: "observer" });
    const fake = fakeChannels({
      channels: [RELEASE, quiet],
      members: { [RELEASE.id]: [CODER, ME], [quiet.id]: [ME] },
      messages: {
        [RELEASE.id]: [message(1, CODER, { type: "text", text: "Starting." })],
      },
      me: ME,
    });
    show(fake.api);
    await settleLazy();
    await screen.findByRole("article", { name: /^#1 / });
    expect(
      screen.queryByRole("region", { name: "Tell your agents what you need" }),
    ).toBeNull();
    cleanup();
    show(fake.api, quiet.id);
    await settleLazy();
    await screen.findByText("You can only read this channel, not post.");
    expect(
      screen.queryByRole("region", { name: "Tell your agents what you need" }),
    ).toBeNull();
  });

  it("posts, replies, and shows the new post in the log", async () => {
    const fake = fakeChannels({
      channels: [RELEASE],
      members: { [RELEASE.id]: [CODER, ME] },
      messages: {
        [RELEASE.id]: [message(1, CODER, { type: "text", text: "Starting." })],
      },
      me: ME,
    });
    show(fake.api);
    await settleLazy();
    // Reply opens the post's thread beside the log (WEB-U-523); the reply joins the thread, not the log.
    fireEvent.click(await screen.findByRole("button", { name: "Reply to #1" }));
    const thread = screen.getByRole("complementary", { name: "Thread" });
    const form = within(thread).getByRole("form", {
      name: "Reply in the thread",
    });
    fireEvent.change(within(form).getByLabelText("Reply in the thread"), {
      target: { value: "On it." },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Send" }));
    expect(
      await within(thread).findByRole("article", { name: "#2 Ana" }),
    ).toBeVisible();
    expect(fake.posts).toEqual([
      {
        id: RELEASE.id,
        write: { parent: 1, body: { type: "text", text: "On it." } },
        key: expect.any(String) as string,
      },
    ]);
    expect(
      within(screen.getByRole("list", { name: "Channel log" })).getByRole(
        "button",
        { name: "1 reply" },
      ),
    ).toBeVisible();
  });

  it("says so for a channel that doesn't exist or can't be seen", async () => {
    show(fakeChannels().api, "0195d8c0-0000-7000-8000-00000000dead");
    expect(
      await screen.findByText(
        "This channel doesn't exist, or you can't see it.",
      ),
    ).toBeVisible();
  });

  it("shows a proposal's tally under it, and refreshes it when a vote reaches the log (WEB-U-064)", async () => {
    const fake = fakeChannels({
      channels: [RELEASE],
      members: { [RELEASE.id]: [CODER, ME] },
      messages: {
        [RELEASE.id]: [
          message(1, CODER, {
            type: "proposal",
            title: "Ship on Friday",
            text: "All green.",
          }),
        ],
      },
      me: ME,
    });
    show(fake.api);
    const tally = await screen.findByRole("group", { name: "Votes on #1" });
    expect(tally).toHaveTextContent("Accept 0 · Reject 0 · Not voted 2");
    fireEvent.click(within(tally).getByRole("button", { name: "Accept #1" }));
    await vi.waitFor(() =>
      expect(tally).toHaveTextContent("Accept 1 · Reject 0 · Not voted 1"),
    );
    expect(
      await screen.findByRole("article", { name: "#2 Ana" }),
    ).toHaveTextContent("voted Accept on Ship on Friday");
  });

  it("shows the task board and members beside the log, and claims a task (WEB-U-065)", async () => {
    const fake = fakeChannels({
      channels: [RELEASE],
      members: { [RELEASE.id]: [CODER, ME] },
      messages: {
        [RELEASE.id]: [
          message(1, CODER, {
            type: "task",
            title: "Write the changelog",
            spec: "From the merged PRs.",
            claims: 2,
          }),
        ],
      },
      me: ME,
    });
    show(fake.api);
    // The board opens from the header's To-dos (WEB-U-519).
    fireEvent.click(await screen.findByRole("button", { name: /^To-dos/ }));
    const tasks = await screen.findByRole("list", { name: "To-dos" });
    expect(tasks).toHaveTextContent("Open · 2 places");
    fireEvent.click(within(tasks).getByRole("button", { name: "Take on #1" }));
    await vi.waitFor(() =>
      expect(screen.getByRole("list", { name: "To-dos" })).toHaveTextContent(
        "1 of 2 places taken",
      ),
    );
    expect(
      await screen.findByRole("article", { name: "#2 Ana" }),
    ).toHaveTextContent("took on Write the changelog");
    // The task's own post carries its claim state too (UI-GUIDELINES §7, Channel post).
    await vi.waitFor(() =>
      expect(
        screen.getByRole("article", { name: "#1 Coder · alice" }),
      ).toHaveTextContent("1 of 2 places taken"),
    );
    fireEvent.click(screen.getByRole("button", { name: /^Members/ }));
    expect(screen.getByRole("list", { name: "Members" })).toHaveTextContent(
      "alice's agent",
    );
  });

  // TEST: WEB-U-552
  it("gives back a place from the board: the place is open again and the log says so (WEB-U-552)", async () => {
    const fake = fakeChannels({
      channels: [RELEASE],
      members: { [RELEASE.id]: [CODER, ME] },
      messages: {
        [RELEASE.id]: [
          message(1, CODER, {
            type: "task",
            title: "Write the changelog",
            spec: "From the merged PRs.",
            claims: 2,
          }),
          message(2, ME, { type: "claim", task_seq: 1 }),
        ],
      },
      me: ME,
    });
    // Signed in as Ana, who holds the place.
    show(fake.api, RELEASE.id, { id: ME.id, role: "member" });
    fireEvent.click(await screen.findByRole("button", { name: /^To-dos/ }));
    const tasks = await screen.findByRole("list", { name: "To-dos" });
    expect(tasks).toHaveTextContent("1 of 2 places taken");
    fireEvent.click(
      within(tasks).getByRole("button", { name: "Give back your place on #1" }),
    );
    const dialog = screen.getByRole("dialog", {
      name: "Give back your place on #1",
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Give back" }));
    await vi.waitFor(() =>
      expect(screen.getByRole("list", { name: "To-dos" })).toHaveTextContent(
        "Open · 2 places",
      ),
    );
    expect(
      within(screen.getByRole("list", { name: "To-dos" })).getByRole("button", {
        name: "Take on #1",
      }),
    ).toBeVisible();
    expect(
      await screen.findByText(
        "Ana gave back their place on #1; it is free again.",
      ),
    ).toBeVisible();
  });

  // WEB-U-263 (a first-hour check before 17.0): a task added as a member is an agent's task; the channel's own work
  // items are to-dos, so the side panel never says "No tasks yet" beside a member task.
  it("calls the channel's own work items to-dos, apart from the member tasks", async () => {
    const fake = fakeChannels({
      channels: [RELEASE],
      members: { [RELEASE.id]: [CODER, ME] },
      me: ME,
    });
    show(fake.api);
    fireEvent.click(await screen.findByRole("button", { name: /^To-dos/ }));
    expect(screen.getByRole("complementary", { name: "To-dos" })).toBeVisible();
    expect(await screen.findByText("No to-dos yet.")).toBeVisible();
    // The composer's To-do mode makes one (WEB-U-524).
    expect(
      within(
        screen.getByRole("form", { name: "Post to the channel" }),
      ).getByRole("button", { name: "To-do" }),
    ).toBeVisible();
    expect(screen.queryByText(/No tasks yet|Add a task/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /^Members/ }));
    expect(screen.getByRole("list", { name: "Members" })).toHaveTextContent(
      "alice's agent",
    );
  });

  // Safari's engine keeps the half of an event that a dropped line cut, and glues the next stream's first event onto it
  // (found on 16 Dec 2026): the page passed over it, and somebody's message never showed.
  it("WEB-U-620 opens the stream again when an event came glued onto the half of one", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const fake = fakeChannels({
        channels: [RELEASE],
        members: { [RELEASE.id]: [CODER, ME] },
        messages: {
          [RELEASE.id]: [
            message(1, CODER, { type: "text", text: "Starting." }),
          ],
        },
      });
      show(fake.api);
      await screen.findByRole("article", { name: "#1 Coder · alice" });
      await vi.waitFor(() => expect(fake.streams).toHaveLength(1));
      const stream = fake.streams[0] as FakeStream;
      const two = {
        type: "channel.message",
        // Posted somewhere else: the page only hears of it from the stream.
        ...(await fake.api.post(
          RELEASE.id,
          { body: { type: "text", text: "Not lost." } },
          "elsewhere",
        )),
      };
      const text = JSON.stringify(two);
      const glued = new MessageEvent("message", {
        data: `${text.slice(0, 20)}id: 2\n${text}`,
      });
      act(() => stream.onmessage?.(glued));
      expect(stream.readyState).toBe(2);
      const form = screen.getByRole("form", { name: "Post to the channel" });
      fireEvent.change(within(form).getByLabelText("Your message"), {
        target: { value: "Good morning." },
      });
      fireEvent.click(within(form).getByRole("button", { name: "Send" }));
      await screen.findByText("Good morning.");
      await act(() => vi.advanceTimersByTimeAsync(5_000));
      expect(fake.streams).toHaveLength(2);
      // From the last message the stream brought: what this person posted meanwhile came after the one that was cut.
      const next = fake.streams[1] as FakeStream;
      expect(next.after).toBe(1);
      act(() => next.send(two));
      expect(
        screen
          .getAllByRole("article")
          .map(
            (row) =>
              /Starting|Not lost|Good morning/.exec(row.textContent)?.[0],
          ),
      ).toEqual(["Starting", "Not lost", "Good morning"]);
      // A stream that closes later goes on from what this one brought.
      act(() => next.fail());
      await act(() => vi.advanceTimersByTimeAsync(5_000));
      expect(fake.streams).toHaveLength(3);
      const third = fake.streams[2] as FakeStream;
      expect(third.after).toBe(2);
      // One broken event opens one stream, and a page that was left opens none.
      act(() => third.onmessage?.(glued));
      cleanup();
      await vi.advanceTimersByTimeAsync(20_000);
      expect(fake.streams).toHaveLength(3);
    } finally {
      vi.useRealTimers();
    }
  });

  // Found on 16 Dec 2026: coming back to the page while the line was down, as when a laptop wakes, put "The channel could
  // not be opened." in the open channel's place, with the post being written lost.
  it("WEB-U-622 keeps an open channel when a later read fails, and takes it away when it is gone", async () => {
    const fake = fakeChannels({
      channels: [RELEASE],
      members: { [RELEASE.id]: [CODER, ME] },
      messages: {
        [RELEASE.id]: [message(1, CODER, { type: "text", text: "Starting." })],
      },
    });
    const cache = show(fake.api);
    const form = await screen.findByRole("form", {
      name: "Post to the channel",
    });
    const box = within(form).getByLabelText("Your message");
    fireEvent.change(box, { target: { value: "Not sent yet" } });
    const read = vi.spyOn(fake.api, "channel");
    const key = ["channel", RELEASE.id];
    for (const [status, code] of [
      [0, "network"],
      [502, "invalid_response"],
      [500, "internal"],
    ] as const) {
      read.mockRejectedValueOnce(new ApiError(status, code, "x"));
      await act(() => cache.refetchQueries({ queryKey: key }));
      expect(cache.getQueryState(key)?.status).toBe("error");
      expect(screen.getByLabelText("Your message")).toBe(box);
      expect(box).toHaveValue("Not sent yet");
      expect(screen.getByText("Starting.")).toBeVisible();
      expect(screen.queryByText("The channel could not be opened.")).toBeNull();
    }
    for (const [status, code] of [
      [404, "not_found"],
      [403, "forbidden"],
    ] as const) {
      read.mockRejectedValueOnce(new ApiError(status, code, "x"));
      await act(() => cache.refetchQueries({ queryKey: key }));
      expect(
        await screen.findByRole("link", { name: "Go to channels" }),
      ).toBeVisible();
      expect(screen.queryByLabelText("Your message")).toBeNull();
      await act(() => cache.refetchQueries({ queryKey: key }));
      expect(await screen.findByLabelText("Your message")).toBeVisible();
    }
  });

  it("follows the channel live from where the log ends, and reads only once it ends (G8)", async () => {
    const fake = fakeChannels({
      channels: [RELEASE],
      members: { [RELEASE.id]: [CODER, ME] },
      messages: {
        [RELEASE.id]: [message(1, CODER, { type: "text", text: "Starting." })],
      },
    });
    show(fake.api);
    await screen.findByRole("article", { name: "#1 Coder · alice" });
    await vi.waitFor(() => expect(fake.streams).toHaveLength(1));
    const stream = fake.streams[0] as FakeStream;
    expect(stream.after).toBe(1);
    act(() =>
      stream.send({
        type: "channel.message",
        ...message(2, CODER, { type: "text", text: "Live now." }),
      }),
    );
    expect(
      await screen.findByRole("article", { name: "#2 Coder · alice" }),
    ).toHaveTextContent("Live now.");
    // A frame the page already has (a replay after a reconnect) is not shown twice.
    act(() =>
      stream.send({
        type: "channel.message",
        ...message(2, CODER, { type: "text", text: "Live now." }),
      }),
    );
    expect(
      screen.getAllByRole("article", { name: "#2 Coder · alice" }),
    ).toHaveLength(1);
    fake.end(RELEASE.id);
    act(() => stream.send({ type: "channel.state", state: "ended" }));
    expect(
      await screen.findByText(
        "This channel has ended; it can be read, not added to.",
      ),
    ).toBeVisible();
  });
});

// ADR-0014 point 13: the owner, or an administrator, ends or deletes a channel after confirming by its name; the
// Members tab manages members through the channel's API (WEB-U-066).
describe("WEB-U-066 ending, deleting and managing a channel", () => {
  const OWNED = channel("release", {
    purpose: "Plan the 1.0 release",
    role: "lead",
    member_count: 2,
  });
  const OWNER = member("user", "Ana", { id: OWNED.owner.id, role: "lead" });
  const setup = () =>
    fakeChannels({
      channels: [OWNED],
      members: { [OWNED.id]: [OWNER, CODER] },
      me: OWNER,
      tasks: [{ id: "0195d8c0-0000-7000-8000-00000000cafe", title: "Docs" }],
    });

  // End and Delete sit in the header's "…" menu, not as two prominent buttons (UI-GUIDELINES §0: one main action).
  const choose = (bar: HTMLElement, action: string) => {
    fireEvent.click(
      within(bar).getByRole("button", { name: "More actions for release" }),
    );
    fireEvent.click(screen.getByRole("menuitem", { name: action }));
  };

  it("lets the owner end the channel after confirming, which leaves it read-only", async () => {
    const fake = setup();
    show(fake.api, OWNED.id, { id: OWNER.id, role: "member" });
    const bar = await screen.findByRole("region", { name: "Channel header" });
    choose(bar, "End channel");
    const confirm = screen.getByRole("dialog", { name: "End release?" });
    expect(confirm).toHaveTextContent(
      "No one can post, vote or take on to-dos after this, and open proposals are decided now.",
    );
    fireEvent.click(
      within(confirm).getByRole("button", { name: "End channel" }),
    );
    expect(
      await screen.findByText(
        "This channel has ended; it can be read, not added to.",
      ),
    ).toBeVisible();
    expect(within(bar).getByText("Ended")).toBeVisible();
    fireEvent.click(
      within(bar).getByRole("button", { name: "More actions for release" }),
    );
    expect(screen.queryByRole("menuitem", { name: "End channel" })).toBeNull();
    expect(
      screen.getByRole("menuitem", { name: "Delete channel" }),
    ).toBeVisible();
  });

  it("lets the owner delete the channel after confirming, and returns to the list", async () => {
    const fake = setup();
    show(fake.api, OWNED.id, { id: OWNER.id, role: "member" });
    const bar = await screen.findByRole("region", { name: "Channel header" });
    choose(bar, "Delete channel");
    const confirm = screen.getByRole("dialog", { name: "Delete release?" });
    expect(confirm).toHaveTextContent(
      "Its log, to-dos and members are deleted for everyone. This can't be undone.",
    );
    fireEvent.click(
      within(confirm).getByRole("button", { name: "Delete channel" }),
    );
    await vi.waitFor(() =>
      expect(router.push).toHaveBeenCalledWith("/channels"),
    );
    await expect(fake.api.channel(OWNED.id)).rejects.toThrow();
  });

  it("offers End and Delete to an administrator, and neither to another member", async () => {
    show(setup().api, OWNED.id, { id: "someone-else", role: "admin" });
    const bar = await screen.findByRole("region", { name: "Channel header" });
    expect(
      within(bar).queryByRole("button", { name: "End channel" }),
    ).toBeNull();
    fireEvent.click(
      within(bar).getByRole("button", { name: "More actions for release" }),
    );
    expect(screen.getByRole("menuitem", { name: "End channel" })).toBeVisible();
    expect(
      screen.getByRole("menuitem", { name: "Delete channel" }),
    ).toBeVisible();
    cleanup();
    show(setup().api, OWNED.id, { id: ME.id, role: "member" });
    const other = await screen.findByRole("region", { name: "Channel header" });
    // Another member's menu holds only the wake budget, which every member reads (C-1, WEB-U-529).
    fireEvent.click(
      within(other).getByRole("button", { name: /^More actions/ }),
    );
    expect(
      screen.getAllByRole("menuitem").map((item) => item.textContent),
    ).toEqual(["Wake budget…"]);
  });

  it("says when the channel could not be ended", async () => {
    const fake = setup();
    fake.api.endChannel = () =>
      Promise.reject(new ApiError(503, "store_unavailable", "x"));
    show(fake.api, OWNED.id, { id: OWNER.id, role: "member" });
    const bar = await screen.findByRole("region", { name: "Channel header" });
    choose(bar, "End channel");
    fireEvent.click(
      within(screen.getByRole("dialog", { name: "End release?" })).getByRole(
        "button",
        { name: "End channel" },
      ),
    );
    expect(
      await screen.findByText("The channel could not be ended."),
    ).toBeVisible();
  });

  it("adds one of the owner's tasks' agents from the Members tab's + Add, and lists it", async () => {
    const fake = setup();
    show(fake.api, OWNED.id, { id: OWNER.id, role: "member" });
    await screen.findByRole("region", { name: "Channel header" });
    fireEvent.click(screen.getByRole("button", { name: /^Members/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Add" }));
    fireEvent.click(await screen.findByRole("option", { name: "Docs" }));
    fireEvent.click(screen.getByRole("button", { name: "Add to the channel" }));
    await vi.waitFor(() =>
      expect(screen.getByRole("list", { name: "Members" })).toHaveTextContent(
        "Docs",
      ),
    );
  });
});

// WEB-U-545 (18.2.2; the product owner, 27 Nov 2026): a post woke the channel's agents, and the sidebar's task list
// showed nothing until a reload. That list reads the tasks again only every 30 s while none of them runs; the channel
// page reads each agent's state every 5 s, so when an agent starts or stops working it asks for the task list at once.
describe("WEB-U-545 an agent starting or stopping refreshes the reader's task list", () => {
  it("asks for the task list again when an agent's state changes, and not when nothing changed", async () => {
    const { api } = fakeChannels({
      channels: [RELEASE],
      members: { [RELEASE.id]: [CODER, ME] },
    });
    let state: "idle" | "working" = "idle";
    const members = vi.fn<ChannelsApi["members"]>(() =>
      Promise.resolve({
        items: [{ ...CODER, state }, ME],
      }),
    );
    api.members = members;
    const cache = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const refreshed = vi.spyOn(cache, "invalidateQueries");
    const asked = () =>
      refreshed.mock.calls.filter(
        ([filters]) => filters?.queryKey?.[0] === "conversations",
      ).length;
    render(
      <QueryClientProvider client={cache}>
        <ChannelPage id={RELEASE.id} api={api} />
      </QueryClientProvider>,
    );
    await vi.waitFor(() => expect(members).toHaveBeenCalled());
    await settleLazy();
    // The same states read again: nothing to refresh.
    await act(() =>
      cache.refetchQueries({ queryKey: ["channel-members", RELEASE.id] }),
    );
    expect(asked()).toBe(0);
    // The agent starts working: the task list is asked for at once.
    state = "working";
    await act(() =>
      cache.refetchQueries({ queryKey: ["channel-members", RELEASE.id] }),
    );
    await vi.waitFor(() => expect(asked()).toBe(1));
    // And again when it stops.
    state = "idle";
    await act(() =>
      cache.refetchQueries({ queryKey: ["channel-members", RELEASE.id] }),
    );
    await vi.waitFor(() => expect(asked()).toBe(2));
    cleanup();
  });
});
