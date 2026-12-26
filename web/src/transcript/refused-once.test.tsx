import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { OptimisticMessage } from "./OptimisticMessage";

afterEach(cleanup);
const TEXT = "And this one from the page.";
const WHY = "The task was busy with another run.";
const card = (more: object) =>
  render(
    <OptimisticMessage
      text={TEXT}
      message={WHY}
      onRetry={() => undefined}
      {...more}
    />,
  );

// Found on 25 Dec 2026 on a real installation: a refused message stood on the page twice, in its card and in the box.
describe("WEB-U-781 a refused message's text stands once", () => {
  it("leaves the text to the box that holds it, and keeps the reason and Retry", () => {
    card({ failed: true, inBox: true });
    expect(screen.queryByText(TEXT)).toBeNull();
    expect(screen.getByRole("alert")).toHaveTextContent(`Not sent. ${WHY}`);
    expect(screen.getByRole("button", { name: "Retry message" })).toBeVisible();
  });

  it("shows the text while the box holds something else, since Retry sends it", () => {
    card({ failed: true, inBox: false });
    expect(screen.getByText(TEXT)).toBeVisible();
  });

  it("shows the text of a message on its way, whatever the box holds", () => {
    card({ inBox: true });
    expect(screen.getByText(TEXT)).toBeVisible();
  });
});
