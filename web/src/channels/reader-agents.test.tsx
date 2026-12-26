import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import { channel, member } from "../test/channels";

import { ChannelMembers } from "./ChannelMembers";
import type { ChannelRole, Member, MemberKind } from "./contract";

const SALARIES = channel("salaries", { role: "lead" });
const KIM = member("user", "kim@example.invalid", {
  id: SALARIES.owner.id,
  role: "lead",
});
const LEE = member("user", "lee@example.invalid", { role: "member" });
const SAM = member("user", "sam@example.invalid", { role: "member" });
const agent = (name: string, role: ChannelRole) =>
  member("conversation", name, { owner_name: LEE.name, role });
const HINT =
  "You can only read this channel, so your agents can only read it too.";

/** The viewer sees the page with these members; `mine` are the agents whose tasks are theirs. */
function show(
  me: Member,
  members: readonly Member[],
  mine: readonly string[] = [],
) {
  const set = vi.fn<
    (
      kind: MemberKind,
      id: string,
      role: ChannelRole,
      name?: string,
    ) => Promise<void>
  >(() => Promise.resolve());
  render(
    <ChannelMembers
      channel={{ ...SALARIES, role: me.role }}
      members={members}
      me={me.id}
      tasks={[
        { id: "0195d8c0-0000-7000-8000-00000000cafe", title: "Audit" },
        ...mine.map((id) => ({ id, title: "In the channel" })),
      ]}
      onSet={set}
      onRemove={() => Promise.resolve()}
    />,
  );
  return set;
}

/** The "…" button of a member's row, if it has one. */
const menuOf = (name: string) =>
  within(
    within(screen.getByRole("list", { name: "Members" })).getByRole(
      "listitem",
      { name: new RegExp(`^${name}`) },
    ),
  ).queryByRole("button", { name: `More actions for ${name}` });

function makeReadOnly(name: string) {
  fireEvent.click(menuOf(name) as HTMLElement);
  fireEvent.click(screen.getByRole("menuitem", { name: "Make read-only" }));
}

function addAudit() {
  fireEvent.click(screen.getByRole("button", { name: "Add" }));
  fireEvent.click(screen.getByRole("option", { name: "Audit" }));
}

describe("WEB-U-778 what reading only means for a person's agents", () => {
  it("adds a reader's agent as a reader, and says so first", async () => {
    const lee = { ...LEE, role: "observer" as const };
    const set = show(lee, [KIM, lee]);
    addAudit();
    expect(screen.getByText(HINT)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Add to the channel" }));
    await vi.waitFor(() =>
      expect(set).toHaveBeenCalledWith(
        "conversation",
        "0195d8c0-0000-7000-8000-00000000cafe",
        "observer",
        "Audit",
      ),
    );
  });

  it("says nothing of it to a member, whose agent joins as one", async () => {
    const set = show(LEE, [KIM, LEE]);
    addAudit();
    expect(screen.queryByText(HINT)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Add to the channel" }));
    await vi.waitFor(() => expect(set.mock.calls[0]?.[2]).toBe("member"));
  });

  it("says why when the gateway refuses", async () => {
    // Made a reader on another page since this one was read.
    const set = show(LEE, [KIM, LEE]);
    set.mockRejectedValueOnce(new ApiError(403, "observer", "x"));
    addAudit();
    fireEvent.click(screen.getByRole("button", { name: "Add to the channel" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(HINT);
  });

  it("lets a member make their own agent a member again, and nobody else's", async () => {
    const mine = agent("Analyst", "observer");
    const sams = member("conversation", "Checker", {
      owner_name: SAM.name,
      role: "observer",
    });
    const set = show(LEE, [KIM, LEE, SAM, mine, sams], [mine.id]);
    expect(menuOf("Checker")).toBeNull();
    fireEvent.click(menuOf("Analyst") as HTMLElement);
    expect(
      screen.getAllByRole("menuitem").map((item) => item.textContent),
    ).toEqual(["Rename…", "Make member", "Remove"]);
    fireEvent.click(screen.getByRole("menuitem", { name: "Make member" }));
    await vi.waitFor(() =>
      expect(set).toHaveBeenCalledWith("conversation", mine.id, "member"),
    );
  });

  it("offers it to nobody who only reads themselves", () => {
    const lee = { ...LEE, role: "observer" as const };
    const mine = agent("Analyst", "observer");
    show(lee, [KIM, lee, mine], [mine.id]);
    fireEvent.click(menuOf("Analyst") as HTMLElement);
    expect(
      screen.getAllByRole("menuitem").map((item) => item.textContent),
    ).toEqual(["Rename…", "Remove"]);
  });

  it("asks before the owner makes someone read-only whose agents vote, by their names", async () => {
    const set = show(KIM, [
      KIM,
      LEE,
      SAM,
      agent("Analyst", "member"),
      agent("Second", "lead"),
      agent("Quiet", "observer"),
    ]);
    makeReadOnly(LEE.name);
    const asked = screen.getByRole("dialog", {
      name: `Make ${LEE.name} read-only?`,
    });
    expect(asked).toHaveTextContent("Analyst and Second");
    expect(asked).not.toHaveTextContent("Quiet");
    fireEvent.click(within(asked).getByRole("button", { name: "Cancel" }));
    expect(set).not.toHaveBeenCalled();
    makeReadOnly(LEE.name);
    fireEvent.click(
      within(screen.getByRole("dialog")).getByRole("button", {
        name: "Make read-only",
      }),
    );
    await vi.waitFor(() =>
      expect(set).toHaveBeenCalledWith("user", LEE.id, "observer"),
    );
    expect(screen.queryByRole("dialog")).toBeNull();
    // Sam has no agent here: nothing to ask.
    makeReadOnly(SAM.name);
    await vi.waitFor(() =>
      expect(set).toHaveBeenLastCalledWith("user", SAM.id, "observer"),
    );
  });
});
