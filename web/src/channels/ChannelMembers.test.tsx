import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import { channel, member } from "../test/channels";

import { ChannelMembers } from "./ChannelMembers";
import type { Channel, ChannelRole, Member, MemberKind } from "./contract";

const RELEASE = channel("release", { role: "lead" });
const OWNER = member("user", "Ana", { id: RELEASE.owner.id, role: "lead" });
const BEN = member("user", "Ben", { role: "member" });
const WATCHER = member("user", "Wu", { role: "observer" });
const CODER = member("conversation", "Coder", {
  owner_name: "Ana",
  role: "member",
});
const REVIEWER = member("conversation", "Reviewer", {
  owner_name: "Ben",
  role: "member",
});
/** An agent whose task title the viewer may see (its owner, or an administrator), with its run. */
const PLANNER = member("conversation", "Planner", {
  owner_name: "Ana",
  title: "Plan the release",
  role: "lead",
  run_status: "running",
});
const members: Member[] = [OWNER, BEN, WATCHER, CODER, REVIEWER, PLANNER];
/** The viewer's own tasks: Reviewer is Ben's, already a member; "Tests" is not in the channel yet. */
const BENS_TASKS = [
  { id: REVIEWER.id, title: "Reviewer" },
  { id: "0195d8c0-0000-7000-8000-00000000beef", title: "Tests" },
];

function show({
  me = OWNER,
  item = RELEASE,
  tasks = [{ id: "0195d8c0-0000-7000-8000-00000000cafe", title: "Docs" }],
  set = vi.fn<
    (kind: MemberKind, id: string, role: ChannelRole) => Promise<void>
  >(() => Promise.resolve()),
  remove = vi.fn<(kind: MemberKind, id: string) => Promise<void>>(() =>
    Promise.resolve(),
  ),
  addPerson = vi.fn<(email: string, role: ChannelRole) => Promise<void>>(() =>
    Promise.resolve(),
  ),
  byEmail = true,
}: {
  me?: Member;
  item?: Channel;
  tasks?: { id: string; title: string }[];
  set?: (kind: MemberKind, id: string, role: ChannelRole) => Promise<void>;
  remove?: (kind: MemberKind, id: string) => Promise<void>;
  addPerson?: (email: string, role: ChannelRole) => Promise<void>;
  byEmail?: boolean;
} = {}) {
  // As the gateway computes `can_open` for the caller: their own tasks only (none of these viewers is an administrator).
  const seen = members.map((value) =>
    value.kind === "conversation"
      ? { ...value, can_open: value.owner_name === me.name }
      : value,
  );
  render(
    <ChannelMembers
      channel={item}
      members={seen}
      me={me.id}
      tasks={tasks}
      onSet={set}
      onRemove={remove}
      {...(byEmail ? { onAddPerson: addPerson } : {})}
    />,
  );
  return { set, remove, addPerson };
}
const list = () => screen.getByRole("list", { name: "Members" });
const row = (name: string) =>
  within(list()).getByRole("listitem", { name: new RegExp(`^${name}`) });
/** Opens a member's "…" menu and chooses an item. */
const choose = (name: string, item: string) => {
  fireEvent.click(
    within(row(name)).getByRole("button", { name: `More actions for ${name}` }),
  );
  fireEvent.click(screen.getByRole("menuitem", { name: item }));
};
/** Opens "+ Add" and returns its search box. */
const addBox = () => {
  fireEvent.click(screen.getByRole("button", { name: "Add" }));
  return screen.getByRole("combobox", { name: "Add to the channel" });
};

// ADR-0014 point 4: the owner manages every member; a conversation's owner adds and removes their own tasks' agents,
// never as lead; a person leaves; an ended channel offers nothing (WEB-U-066). Rows are light (UI-GUIDELINES §0):
// agents by task title with a status dot and its word, a role only when it isn't a plain member, and the changes in
// each row's "…" menu; adding is one search box behind "+ Add", everyone joining as a member.
describe("WEB-U-066 channel membership", () => {
  it("lists agents by task title with their run, and a role only when it isn't a plain member", () => {
    show();
    const planner = row("Planner");
    // Whose agent, in words (WEB-U-527): the viewer's own.
    expect(planner).toHaveTextContent("Your agent");
    expect(planner).toHaveTextContent("Working");
    expect(planner.querySelector(".member-dot")).toHaveAttribute(
      "data-tone",
      "info",
    );
    expect(within(planner).getByText("Lead")).toBeVisible();
    // Without a title the agent reads by its name and owner; a plain member carries no badge.
    expect(row("Coder")).toBeVisible();
    expect(within(row("Ben")).queryByText("Member")).toBeNull();
    expect(within(row("Wu")).getByText("Reads only")).toBeVisible();
    // No role pickers or Remove buttons in the rows themselves.
    expect(screen.queryByRole("button", { name: /^Role for/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Remove/ })).toBeNull();
  });

  // Decided before 17.0: an agent's name opens its task page, where its run shows live; a person's name links nowhere,
  // and neither does a task the viewer may not open (the gateway's `can_open`: its owner, or an administrator).
  it("links each agent's name to its task, and a person's to nothing", () => {
    show({ item: { ...RELEASE, state: "ended" } });
    expect(
      within(row("Planner")).getByRole("link", {
        name: "Planner",
      }),
    ).toHaveAttribute("href", `/c/${PLANNER.id}`);
    expect(
      within(row("Coder")).getByRole("link", { name: "Coder" }),
    ).toHaveAttribute("href", `/c/${CODER.id}`);
    expect(within(row("Ben")).queryByRole("link")).toBeNull();
    // Reviewer is Ben's task: Ana may not open it.
    expect(within(row("Reviewer")).queryByRole("link")).toBeNull();
    expect(within(list()).getAllByRole("link")).toHaveLength(2);
    cleanup();
    show({ me: BEN, tasks: BENS_TASKS });
    expect(
      within(row("Reviewer")).getByRole("link", {
        name: "Reviewer",
      }),
    ).toHaveAttribute("href", `/c/${REVIEWER.id}`);
    expect(within(list()).getAllByRole("link")).toHaveLength(1);
  });

  it("lets the owner change any other member's role and remove them after confirming by name, from the row's menu", async () => {
    const { set, remove } = show();
    expect(
      within(row("Ana")).queryByRole("button", { name: /^More actions/ }),
    ).toBeNull();
    fireEvent.click(
      within(row("Ben")).getByRole("button", { name: "More actions for Ben" }),
    );
    expect(
      screen.getAllByRole("menuitem").map((item) => item.textContent),
    ).toEqual(["Make lead", "Make read-only", "Remove"]);
    fireEvent.keyDown(screen.getAllByRole("menuitem")[0] as HTMLElement, {
      key: "Escape",
    });
    fireEvent.click(
      within(row("Coder")).getByRole("button", {
        name: "More actions for Coder",
      }),
    );
    expect(
      screen.getAllByRole("menuitem").map((item) => item.textContent),
    ).toEqual([
      "Open task",
      "Rename…",
      "Make lead",
      "Make read-only",
      "Remove",
    ]);
    expect(screen.getByRole("menuitem", { name: "Open task" })).toHaveAttribute(
      "href",
      `/c/${CODER.id}`,
    );
    fireEvent.keyDown(screen.getAllByRole("menuitem")[0] as HTMLElement, {
      key: "Escape",
    });
    fireEvent.click(
      within(row("Ben")).getByRole("button", { name: "More actions for Ben" }),
    );
    fireEvent.click(screen.getByRole("menuitem", { name: "Make read-only" }));
    // Ben has an agent here, which goes along: asked first (WEB-U-778).
    fireEvent.click(
      within(
        screen.getByRole("dialog", { name: "Make Ben read-only?" }),
      ).getByRole("button", { name: "Make read-only" }),
    );
    await vi.waitFor(() =>
      expect(set).toHaveBeenCalledWith("user", BEN.id, "observer"),
    );
    choose("Coder", "Remove");
    const confirm = screen.getByRole("dialog", {
      name: "Remove Coder from the channel?",
    });
    expect(remove).not.toHaveBeenCalled();
    fireEvent.click(within(confirm).getByRole("button", { name: "Remove" }));
    await vi.waitFor(() =>
      expect(remove).toHaveBeenCalledWith("conversation", CODER.id),
    );
    // The note follows the removal's own round trip, so it is read until it is in: the status region already holds
    // the role change's note, and a read right after the call saw that one (CI's runner).
    await vi.waitFor(() =>
      expect(screen.getByRole("status")).toHaveTextContent("Removed Coder."),
    );
  });

  it("adds one of the owner's tasks' agents as a member from + Add, offering only tasks not already in it", async () => {
    const { set } = show({
      tasks: [
        { id: CODER.id, title: "Coder" },
        { id: "0195d8c0-0000-7000-8000-00000000cafe", title: "Docs" },
      ],
    });
    expect(screen.queryByRole("combobox")).toBeNull();
    const box = addBox();
    expect(box).toHaveFocus();
    expect(
      screen.getAllByRole("option").map((option) => option.textContent),
    ).toEqual(["Docs"]);
    fireEvent.click(screen.getByRole("option", { name: "Docs" }));
    // Its name in the channel is asked first (A12, WEB-U-528), the task's title offered.
    fireEvent.click(screen.getByRole("button", { name: "Add to the channel" }));
    await vi.waitFor(() =>
      expect(set).toHaveBeenCalledWith(
        "conversation",
        "0195d8c0-0000-7000-8000-00000000cafe",
        "member",
        "Docs",
      ),
    );
    expect(await screen.findByRole("status")).toHaveTextContent("Added Docs.");
  });

  // The agents go with their person (GW-I-463), so the question says it before they do.
  it("WEB-U-634 says what goes with a person, with an agent alone and with yourself", () => {
    show({});
    const asked = (name: string) => {
      choose(name, "Remove");
      const dialog = screen.getByRole("dialog", {
        name: `Remove ${name} from the channel?`,
      });
      const text = dialog.textContent;
      fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
      return text;
    };
    expect(asked("Ben")).toContain(
      "They and their agents can no longer read or post here, vote or take on to-dos. What they posted stays in the log.",
    );
    expect(asked("Coder")).toContain(
      "This agent can no longer read or post here, vote or take on to-dos. What it posted stays in the log.",
    );
    cleanup();
    show({ me: BEN, tasks: BENS_TASKS });
    fireEvent.click(screen.getByRole("button", { name: "Leave channel" }));
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "You and your agents can no longer read or post here, vote or take on to-dos. If someone adds you again, add your agents again too.",
    );
  });

  it("lets the owner add a person by exact email, and names an unknown email as a workspace share does", async () => {
    const addPerson = vi
      .fn<(email: string, role: ChannelRole) => Promise<void>>()
      .mockRejectedValueOnce(new ApiError(404, "user_not_found", "x"))
      .mockResolvedValueOnce(undefined);
    show({ addPerson });
    const box = addBox();
    expect(box).toHaveAttribute(
      "placeholder",
      "Search your tasks, or type an email",
    );
    fireEvent.change(box, { target: { value: " cy@example.invalid " } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "No account uses that email.",
    );
    expect(addPerson).toHaveBeenLastCalledWith("cy@example.invalid", "member");
    fireEvent.change(box, { target: { value: "cy@example.invalid" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Added cy@example.invalid.",
    );
  });

  it("names the by-email refusals as a workspace share does, and a rate limit", async () => {
    const addPerson = vi
      .fn<(email: string, role: ChannelRole) => Promise<void>>()
      .mockRejectedValueOnce(new ApiError(400, "invalid_request", "x"))
      .mockRejectedValueOnce(new ApiError(429, "rate_limited", "x"));
    show({ addPerson });
    const box = addBox();
    for (const words of [
      "Enter one email address, not your own.",
      "Too many people were added just now; try again later.",
    ]) {
      fireEvent.change(box, { target: { value: "ana@example.invalid" } });
      fireEvent.keyDown(box, { key: "Enter" });
      expect(await screen.findByText(words)).toBeVisible();
    }
  });

  it("offers no email until the gateway adds people by email, and none to anyone but the owner", () => {
    show({ byEmail: false });
    expect(addBox()).toHaveAttribute("placeholder", "Search your tasks");
    cleanup();
    show({ me: BEN, tasks: BENS_TASKS });
    expect(addBox()).toHaveAttribute("placeholder", "Search your tasks");
  });

  it("lets a member add and remove only their own tasks' agents, and leave", async () => {
    const { set, remove } = show({ me: BEN, tasks: BENS_TASKS });
    expect(
      within(row("Coder")).queryByRole("button", {
        name: /^More actions/,
      }),
    ).toBeNull();
    fireEvent.click(
      within(row("Reviewer")).getByRole("button", {
        name: "More actions for Reviewer",
      }),
    );
    // Not the owner: no roles to give to others, and their own agent is a member: only opening the task and Remove.
    expect(
      screen.getAllByRole("menuitem").map((item) => item.textContent),
    ).toEqual(["Open task", "Rename…", "Remove"]);
    fireEvent.keyDown(screen.getAllByRole("menuitem")[0] as HTMLElement, {
      key: "Escape",
    });
    const box = addBox();
    fireEvent.click(screen.getByRole("option", { name: "Tests" }));
    fireEvent.click(screen.getByRole("button", { name: "Add to the channel" }));
    await vi.waitFor(() =>
      expect(set).toHaveBeenCalledWith(
        "conversation",
        "0195d8c0-0000-7000-8000-00000000beef",
        "member",
        "Tests",
      ),
    );
    expect(box).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Leave channel" }));
    const confirm = screen.getByRole("dialog", { name: "Leave release?" });
    fireEvent.click(
      within(confirm).getByRole("button", { name: "Leave channel" }),
    );
    await vi.waitFor(() => expect(remove).toHaveBeenCalledWith("user", BEN.id));
  });

  it("lets an observer add their own tasks' agents and leave, as the API allows", () => {
    show({ me: WATCHER, tasks: [{ id: "t-1", title: "Notes" }] });
    addBox();
    expect(screen.getByRole("option", { name: "Notes" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Leave channel" })).toBeVisible();
  });

  it("says why no task is offered", () => {
    show({ tasks: [{ id: CODER.id, title: "Coder" }] });
    addBox();
    expect(screen.getByText("All your tasks are already in it.")).toBeVisible();
    cleanup();
    show({ tasks: [] });
    addBox();
    expect(screen.getByText("You have no tasks yet.")).toBeVisible();
  });

  it("offers nothing on an ended channel, or to someone who isn't a member", () => {
    show({ item: { ...RELEASE, state: "ended" } });
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.queryByRole("combobox")).toBeNull();
    cleanup();
    show({
      me: member("user", "Visitor"),
      item: { ...RELEASE, role: null },
    });
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.queryByRole("combobox")).toBeNull();
  });

  it("names each refusal", async () => {
    const set = vi
      .fn<(kind: MemberKind, id: string, role: ChannelRole) => Promise<void>>()
      .mockRejectedValueOnce(new ApiError(409, "channel_full", "x"))
      .mockRejectedValueOnce(new ApiError(403, "not_owner", "x"))
      .mockRejectedValueOnce(new ApiError(404, "not_found", "x"));
    show({ set });
    for (const [item, words] of [
      ["Make read-only", "This channel has as many members as it can take."],
      ["Make lead", "Only the channel's owner can do that."],
      ["Make read-only", "That member or task no longer exists."],
    ] as const) {
      choose("Ben", item);
      if (item === "Make read-only")
        fireEvent.click(
          within(screen.getByRole("dialog")).getByRole("button", {
            name: item,
          }),
        );
      expect(await screen.findByRole("alert")).toHaveTextContent(words);
    }
  });
});

// WEB-U-525 (ADR-0014's amendment of 20 Nov 2026, A7): an agent's row says its live state in the channel, as the
// header counts it: a waiting agent reads Waiting, not its task's run; a gateway without the state keeps the run's words.
describe("WEB-U-525 a member's live state", () => {
  it("names each live state with its tone, and falls back to the run", () => {
    const states = [
      ["working", "Working", "info"],
      ["waiting", "Waiting for the channel", "info"],
      ["waking", "Waking", "info"],
      ["idle", "Idle", "muted"],
      ["held", "Held: budget or limit reached", "warn"],
      ["unreachable", "Can't be woken", "danger"],
    ] as const;
    const agents = states.map(([state]) =>
      member("conversation", `Task ${state}`, {
        title: `Task ${state}`,
        owner_name: "Ana",
        run_status: "running",
        state,
      }),
    );
    const older = member("conversation", "Older", {
      title: "Task older",
      owner_name: "Ana",
      run_status: "completed",
    });
    render(
      <ChannelMembers
        channel={RELEASE}
        members={[OWNER, ...agents, older]}
        me={OWNER.id}
        tasks={[]}
        onSet={() => Promise.resolve()}
        onRemove={() => Promise.resolve()}
      />,
    );
    for (const [state, words, tone] of states) {
      const one = row(`Task ${state}`);
      expect(one).toHaveTextContent(words);
      expect(one.querySelector(".member-dot")).toHaveAttribute(
        "data-tone",
        tone,
      );
    }
    expect(row("Task waiting")).not.toHaveTextContent("Working");
    expect(row("Older")).toHaveTextContent("Done");
    expect(row("Older").querySelector(".member-dot")).toHaveAttribute(
      "data-tone",
      "ok",
    );
  });
});

// WEB-U-527 (the review of 20 Nov 2026): an agent's quiet line says whose agent it is in words, by the owner's name as
// the list shows people, the viewer's own as theirs; the row's name is its name in the channel (A12).
describe("WEB-U-527 whose agent, in words", () => {
  it("says whose agent it is, the viewer's as theirs, and never its title", () => {
    const mine = member("conversation", "Agent", {
      owner_name: "Ana",
      title: "Settle the prices",
      run_status: "running",
      state: "working",
    });
    const bens = member("conversation", "Reviewer", {
      owner_name: "Ben",
      title: "Review the prices",
      run_status: "completed",
      state: "idle",
    });
    const named = member("conversation", "Forecast", {
      owner_name: "Ana",
      title: "Forecast Q4",
      run_status: "completed",
    });
    render(
      <ChannelMembers
        channel={RELEASE}
        members={[OWNER, BEN, mine, bens, named]}
        me={OWNER.id}
        tasks={[]}
        onSet={() => Promise.resolve()}
        onRemove={() => Promise.resolve()}
      />,
    );
    expect(row("Agent")).toHaveTextContent("Working · Your agent");
    expect(row("Reviewer")).toHaveTextContent("Idle · Ben's agent");
    expect(row("Forecast")).toHaveTextContent("Done · Your agent");
    expect(row("Reviewer")).not.toHaveTextContent("Review the prices");
  });
});

// WEB-U-528 (ADR-0014's amendment A12, decided on 20 Nov 2026): an agent member has a name in the channel, which every
// member sees. Adding one of the viewer's tasks asks for it, offering the task's title; the agent's owner renames it
// from its row's menu; a row reads by the name, never by a title.
describe("WEB-U-528 a member's name in the channel", () => {
  it("asks the name when adding an agent, offering the task's title", async () => {
    const { set } = show({
      tasks: [{ id: "0195d8c0-0000-7000-8000-00000000cafe", title: "Docs" }],
    });
    addBox();
    fireEvent.click(screen.getByRole("option", { name: "Docs" }));
    const name = screen.getByRole("textbox", {
      name: "Its name in this channel",
    });
    expect(name).toHaveValue("Docs");
    expect(set).not.toHaveBeenCalled();
    fireEvent.change(name, { target: { value: "Docs writer" } });
    fireEvent.click(screen.getByRole("button", { name: "Add to the channel" }));
    await vi.waitFor(() =>
      expect(set).toHaveBeenCalledWith(
        "conversation",
        "0195d8c0-0000-7000-8000-00000000cafe",
        "member",
        "Docs writer",
      ),
    );
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Added Docs writer.",
    );
  });

  it("lets the agent's owner rename it, and reads every row by its name", async () => {
    const { set } = show();
    // Rows by name: Planner's task title is the viewer's, yet the row says the name everyone sees.
    expect(row("Planner")).toBeVisible();
    expect(within(list()).queryByText("Plan the release")).toBeNull();
    choose("Planner", "Rename…");
    const name = screen.getByRole("textbox", {
      name: "Its name in this channel",
    });
    expect(name).toHaveValue("Planner");
    fireEvent.change(name, { target: { value: "Release planner" } });
    fireEvent.click(screen.getByRole("button", { name: "Save the name" }));
    await vi.waitFor(() =>
      expect(set).toHaveBeenCalledWith(
        "conversation",
        PLANNER.id,
        "lead",
        "Release planner",
      ),
    );
  });

  it("offers Rename only on the viewer's own agents", () => {
    show();
    fireEvent.click(
      within(row("Reviewer")).getByRole("button", {
        name: /^More actions for Reviewer/,
      }),
    );
    expect(screen.queryByRole("menuitem", { name: "Rename…" })).toBeNull();
  });
});

describe("WEB-U-530 a member whose woken run failed", () => {
  it("reads as failed, not idle", () => {
    const failed = member("conversation", "Analyst", {
      title: "Analyst",
      owner_name: "Ana",
      run_status: "failed",
      state: "idle",
    });
    render(
      <ChannelMembers
        channel={RELEASE}
        members={[OWNER, failed]}
        me={OWNER.id}
        tasks={[]}
        onSet={() => Promise.resolve()}
        onRemove={() => Promise.resolve()}
      />,
    );
    expect(row("Analyst")).toHaveTextContent("Failed");
    expect(row("Analyst")).not.toHaveTextContent("Idle");
    expect(row("Analyst").querySelector(".member-dot")).toHaveAttribute(
      "data-tone",
      "danger",
    );
  });
});

describe("WEB-U-528 an agent added before names", () => {
  it("shows its owner its task's title and how to name it; others see it as before", () => {
    const mine = member("conversation", "Agent", {
      title: "Q3 pricing",
      owner_name: "Ana",
      run_status: "completed",
      state: "idle",
      named: false,
    });
    const bens = member("conversation", "Agent", {
      owner_name: "Ben",
      run_status: "completed",
      state: "idle",
      named: false,
    });
    render(
      <ChannelMembers
        channel={RELEASE}
        members={[OWNER, mine, bens]}
        me={OWNER.id}
        tasks={[]}
        onSet={() => Promise.resolve()}
        onRemove={() => Promise.resolve()}
      />,
    );
    expect(row("Q3 pricing")).toHaveTextContent(
      "Name it so others can ask it with @.",
    );
    const theirs = within(list()).getAllByRole("listitem").at(-1);
    expect(theirs).toHaveTextContent("Ben's agent");
    expect(theirs).not.toHaveTextContent("Name it");
  });
});
