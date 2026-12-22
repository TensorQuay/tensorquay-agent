import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ChannelComposer } from "./ChannelComposer";
import type { ChannelUpload } from "./contract";
import { MemberSearch, type Chosen } from "./MemberSearch";

/** Somewhere else on the page, for a focus that isn't on the × pressed. */
function Elsewhere() {
  return <button type="button">Elsewhere</button>;
}

function Members({ people }: { people: string[] }) {
  const [chosen, setChosen] = useState<Chosen>({ agents: [], people });
  return (
    <>
      <MemberSearch
        api={{ myTasks: () => Promise.resolve([]) }}
        chosen={chosen}
        onChange={setChosen}
        disabled={false}
      />
      <Elsewhere />
    </>
  );
}

function members(people: string[]) {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Members people={people} />
    </QueryClientProvider>,
  );
}

const remove = (name: string) =>
  screen.getByRole("button", { name: `Remove ${name}` });

/** Presses the × with the focus on it, as a keyboard does. */
function pressFocused(button: HTMLElement) {
  button.focus();
  fireEvent.click(button);
}

afterEach(() => {
  vi.unstubAllGlobals();
});

/** A touch screen: focusing a text box would open its keyboard. */
function touch() {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: query === "(pointer: coarse)",
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }));
}

// TEST: WEB-U-594
// The keyboard's focus doesn't fall to the page when a new channel's member or a file waiting to be sent goes: the next
// ×, else the previous one, else the box beside them (as WEB-U-588 and WEB-U-592 do elsewhere).
describe("WEB-U-594 a channel's × hands the focus on", () => {
  it("a new channel's member: the next ×, then the previous one, then the search box", () => {
    members([
      "ana@example.invalid",
      "bo@example.invalid",
      "cy@example.invalid",
    ]);
    pressFocused(remove("bo@example.invalid"));
    expect(remove("cy@example.invalid")).toHaveFocus();
    pressFocused(remove("cy@example.invalid"));
    expect(remove("ana@example.invalid")).toHaveFocus();
    pressFocused(remove("ana@example.invalid"));
    expect(
      screen.getByLabelText("Who's in it", { selector: "input" }),
    ).toHaveFocus();
  });

  it("a new channel's member: the search box takes the focus without opening its suggestions", async () => {
    members(["ana@example.invalid"]);
    pressFocused(remove("ana@example.invalid"));
    const search = screen.getByLabelText("Who's in it", { selector: "input" });
    expect(search).toHaveFocus();
    // Still closed once anything the handover set off has run.
    await act(async () => {
      await new Promise((settled) => setTimeout(settled));
    });
    expect(search).toHaveAttribute("aria-expanded", "false");
    // The person's own focus still opens them.
    act(() => search.blur());
    act(() => search.focus());
    expect(search).toHaveAttribute("aria-expanded", "true");
  });

  it("a new channel's member: a focus elsewhere stays", () => {
    members(["ana@example.invalid", "bo@example.invalid"]);
    const elsewhere = screen.getByRole("button", { name: "Elsewhere" });
    elsewhere.focus();
    fireEvent.click(remove("bo@example.invalid"));
    expect(elsewhere).toHaveFocus();
  });

  async function files(...names: string[]) {
    let n = 0;
    render(
      <>
        <ChannelComposer
          memberRole="member"
          state="open"
          replyTo={null}
          onCancelReply={vi.fn()}
          onPost={vi.fn(() => Promise.resolve())}
          onUpload={(chosen: File) =>
            Promise.resolve<ChannelUpload>({
              id: `u-${++n}`,
              name: chosen.name,
              size: chosen.size,
            })
          }
          onRemoveUpload={() => Promise.resolve()}
        />
        <Elsewhere />
      </>,
    );
    fireEvent.change(
      screen.getByLabelText("Choose files to attach", { selector: "input" }),
      {
        target: { files: names.map((name) => new File(["x"], name)) },
      },
    );
    const chips = await screen.findByRole("list", { name: "Files to send" });
    await vi.waitFor(() =>
      expect(within(chips).getAllByRole("listitem")).toHaveLength(names.length),
    );
  }

  it("a file to send: the next ×, then the previous one, then the message box", async () => {
    await files("a.txt", "b.txt", "c.txt");
    pressFocused(remove("b.txt"));
    expect(remove("c.txt")).toHaveFocus();
    pressFocused(remove("c.txt"));
    expect(remove("a.txt")).toHaveFocus();
    pressFocused(remove("a.txt"));
    expect(screen.getByRole("textbox", { name: "Your message" })).toHaveFocus();
  });

  it("a file to send: a focus elsewhere stays", async () => {
    await files("a.txt", "b.txt");
    const elsewhere = screen.getByRole("button", { name: "Elsewhere" });
    elsewhere.focus();
    fireEvent.click(remove("b.txt"));
    expect(elsewhere).toHaveFocus();
  });

  it("on a touch screen: the next × still, but never a text box", async () => {
    touch();
    members(["ana@example.invalid", "bo@example.invalid"]);
    pressFocused(remove("ana@example.invalid"));
    expect(remove("bo@example.invalid")).toHaveFocus();
    pressFocused(remove("bo@example.invalid"));
    expect(
      screen.getByLabelText("Who's in it", { selector: "input" }),
    ).not.toHaveFocus();
    await files("a.txt");
    pressFocused(remove("a.txt"));
    expect(
      screen.getByRole("textbox", { name: "Your message" }),
    ).not.toHaveFocus();
  });
});
