import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { AttachmentChips } from "./AttachmentChips";
import type { Attachment } from "./use-attachments";

const chip: Attachment = {
  key: "k-1",
  name: "notes.txt",
  size: 120,
  status: "done",
  loaded: 120,
  path: "uploads/notes.txt",
  error: null,
  preview: null,
};

// WEB-U-273 (decided on 15 Dec 2026): a chip's remove button with the keyboard's focus keeps it while the message is
// sent, instead of a native disabled that drops it to the page; it removes nothing meanwhile. Unfocused it is disabled.
describe("WEB-U-273 a chip's remove button keeps the keyboard's focus", () => {
  it("stays focused and removes nothing while the message is sent", () => {
    const onRemove = vi.fn();
    const { rerender } = render(
      <AttachmentChips items={[chip]} onRemove={onRemove} />,
    );
    const remove = screen.getByRole("button", { name: /notes\.txt/ });
    remove.focus();
    rerender(<AttachmentChips items={[chip]} onRemove={onRemove} disabled />);
    expect(remove).toHaveFocus();
    expect(remove).not.toBeDisabled();
    expect(remove).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(remove);
    expect(onRemove).not.toHaveBeenCalled();
    rerender(<AttachmentChips items={[chip]} onRemove={onRemove} />);
    expect(remove).not.toHaveAttribute("aria-disabled");
    fireEvent.click(remove);
    expect(onRemove).toHaveBeenCalledWith("k-1");
  });

  it("keeps it when the window loses the focus, not when the person moves away", () => {
    const { rerender } = render(
      <AttachmentChips items={[chip]} onRemove={vi.fn()} />,
    );
    const remove = screen.getByRole("button", { name: /notes\.txt/ });
    remove.focus();
    const away = vi.spyOn(document, "hasFocus").mockReturnValue(false);
    fireEvent.blur(remove);
    away.mockRestore();
    rerender(<AttachmentChips items={[chip]} onRemove={vi.fn()} disabled />);
    expect(remove).toHaveAttribute("aria-disabled", "true");
    fireEvent.blur(remove);
    expect(remove).toBeDisabled();
    expect(remove).not.toHaveAttribute("aria-disabled");
  });

  it("says it went with the sent message while it had the focus, so the composer can hand the focus on", () => {
    const onGone = vi.fn();
    const chips = (items: readonly Attachment[], disabled: boolean) => (
      <AttachmentChips
        items={items}
        onRemove={vi.fn()}
        onGone={onGone}
        disabled={disabled}
      />
    );
    const { rerender } = render(chips([chip], false));
    screen.getByRole("button", { name: /notes\.txt/ }).focus();
    rerender(chips([chip], true));
    rerender(chips([], true));
    expect(onGone).toHaveBeenCalledOnce();
  });

  it("says so with several files too: the others can't take the focus while the message is sent", () => {
    const onGone = vi.fn();
    const other: Attachment = { ...chip, key: "k-2", name: "other.txt" };
    const chips = (items: readonly Attachment[], disabled: boolean) => (
      <AttachmentChips
        items={items}
        onRemove={vi.fn()}
        onGone={onGone}
        disabled={disabled}
      />
    );
    const { rerender } = render(chips([chip, other], false));
    screen.getByRole("button", { name: /notes\.txt/ }).focus();
    rerender(chips([chip, other], true));
    rerender(chips([], true));
    expect(onGone).toHaveBeenCalledOnce();
  });

  it("says nothing when the person removes it: that is their own move", () => {
    const onGone = vi.fn();
    const chips = (items: readonly Attachment[]) => (
      <AttachmentChips items={items} onRemove={vi.fn()} onGone={onGone} />
    );
    const { rerender } = render(chips([chip]));
    screen.getByRole("button", { name: /notes\.txt/ }).focus();
    rerender(chips([]));
    expect(onGone).not.toHaveBeenCalled();
  });

  it("says nothing when it goes with the sent message while the focus is elsewhere", () => {
    const onGone = vi.fn();
    // The message being sent (disabled) on both renders: only the focus check keeps it quiet.
    const chips = (items: readonly Attachment[]) => (
      <>
        <AttachmentChips
          items={items}
          onRemove={vi.fn()}
          onGone={onGone}
          disabled
        />
        <button type="button">Elsewhere</button>
      </>
    );
    const { rerender } = render(chips([chip]));
    screen.getByRole("button", { name: "Elsewhere" }).focus();
    rerender(chips([]));
    expect(onGone).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Elsewhere" })).toHaveFocus();
  });

  it("is disabled as before when it never had the focus", () => {
    render(<AttachmentChips items={[chip]} onRemove={vi.fn()} disabled />);
    const remove = screen.getByRole("button", { name: /notes\.txt/ });
    expect(remove).toBeDisabled();
    expect(remove).not.toHaveAttribute("aria-disabled");
  });
});

// TEST: WEB-U-588
// WEB-U-588 (decided on 15 Dec 2026, WEB-U-273's rule): a chip the person removes takes its button away; the focus goes to
// the next chip's remove button, or the previous one's when it was the last, and with no chip left the composer is told
// (onGone) so the message box takes it, never the page.
describe("WEB-U-588 removing a chip moves the focus to a neighbour", () => {
  const three = ["a.txt", "b.txt", "c.txt"].map((name, index): Attachment => ({
    ...chip,
    key: `k-${index}`,
    name,
  }));
  function chips(onGone = vi.fn()) {
    const onRemove = vi.fn();
    const view = (items: readonly Attachment[]) => (
      <AttachmentChips items={items} onRemove={onRemove} onGone={onGone} />
    );
    const result = render(view(three));
    const press = (name: string, left: readonly Attachment[]) => {
      const remove = screen.getByRole("button", { name: `Remove ${name}` });
      remove.focus();
      fireEvent.click(remove);
      result.rerender(view(left));
    };
    return { onRemove, onGone, press };
  }

  it("goes to the next chip's remove button", () => {
    const { onRemove, onGone, press } = chips();
    press("b.txt", [three[0], three[2]] as Attachment[]);
    expect(onRemove).toHaveBeenCalledWith("k-1");
    expect(screen.getByRole("button", { name: "Remove c.txt" })).toHaveFocus();
    expect(onGone).not.toHaveBeenCalled();
  });

  it("goes to the previous one when the last is removed", () => {
    const { press } = chips();
    press("c.txt", [three[0], three[1]] as Attachment[]);
    expect(screen.getByRole("button", { name: "Remove b.txt" })).toHaveFocus();
  });

  it("leaves a focus that is elsewhere, as after a click that doesn't focus the button", () => {
    const onGone = vi.fn();
    const view = (items: readonly Attachment[]) => (
      <>
        <AttachmentChips items={items} onRemove={vi.fn()} onGone={onGone} />
        <button type="button">Elsewhere</button>
      </>
    );
    const { rerender } = render(view([three[0]] as Attachment[]));
    const elsewhere = screen.getByRole("button", { name: "Elsewhere" });
    elsewhere.focus();
    fireEvent.click(screen.getByRole("button", { name: "Remove a.txt" }));
    rerender(view([]));
    expect(elsewhere).toHaveFocus();
    expect(onGone).not.toHaveBeenCalled();
  });

  it("leaves the neighbour keeping it while the message is then sent", () => {
    const onGone = vi.fn();
    const view = (items: readonly Attachment[], disabled: boolean) => (
      <AttachmentChips
        items={items}
        onRemove={vi.fn()}
        onGone={onGone}
        disabled={disabled}
      />
    );
    const { rerender } = render(view(three.slice(0, 2), false));
    const first = screen.getByRole("button", { name: "Remove a.txt" });
    first.focus();
    fireEvent.click(first);
    rerender(view(three.slice(1, 2), false));
    rerender(view(three.slice(1, 2), true));
    const next = screen.getByRole("button", { name: "Remove b.txt" });
    expect(next).toHaveFocus();
    expect(next).not.toBeDisabled();
    expect(next).toHaveAttribute("aria-disabled", "true");
    rerender(view([], true));
    expect(onGone).toHaveBeenCalledOnce();
  });

  it("tells the composer when no chip is left", () => {
    const { onGone, press } = chips();
    press("c.txt", [three[0], three[1]] as Attachment[]);
    press("b.txt", [three[0]] as Attachment[]);
    press("a.txt", []);
    expect(onGone).toHaveBeenCalledOnce();
  });
});
