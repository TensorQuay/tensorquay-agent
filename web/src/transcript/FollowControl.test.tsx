import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { FollowControl } from "./FollowControl";

describe("WEB-U-015 jump control copy", () => {
  it.each([
    [0, "Jump to latest"],
    [1, "Jump to latest · 1 new"],
    [3, "Jump to latest · 3 new"],
  ] as const)(
    "labels %i unseen updates without a zero count",
    (unseen, label) => {
      const resume = vi.fn();
      render(<FollowControl unseen={unseen} onResume={resume} />);
      fireEvent.click(screen.getByRole("button", { name: label }));
      expect(resume).toHaveBeenCalledOnce();
      expect(screen.queryByText(/0 new/)).toBeNull();
    },
  );

  // Owner, 11 Dec 2026: a round ↓ floating over the transcript; the count is a badge, read once through the name.
  it.each([
    [0, null],
    [3, "3"],
    [99, "99"],
    [100, "99+"],
  ] as const)(
    "shows %i unseen updates as a badge the name already says",
    (unseen, badge) => {
      const { container } = render(
        <FollowControl unseen={unseen} onResume={() => {}} />,
      );
      const button = screen.getByRole("button", { name: /^Jump to latest/ });
      expect(button.textContent).toBe("");
      expect(button.querySelector("svg")).not.toBeNull();
      const count = container.querySelector(".follow-count");
      expect(count?.textContent ?? null).toBe(badge);
      if (count) expect(count.getAttribute("aria-hidden")).toBe("true");
    },
  );
});
