import { fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it } from "vitest";

import { WhoMayUse } from "./WhoMayUse";

const people = {
  "u-1": "ana@example.invalid",
  "u-2": "bo@example.invalid",
  "u-3": "cy@example.invalid",
};

function Chosen({ initial }: { initial: string[] }) {
  const [users, setUsers] = useState<"all" | string[]>(initial);
  return (
    <>
      <WhoMayUse
        people={people}
        users={users}
        error={undefined}
        onChange={setUsers}
      />
      <button type="button">Elsewhere</button>
    </>
  );
}
const x = (email: string) =>
  screen.getByRole("button", { name: `Remove ${email}` });
function remove(email: string) {
  const button = x(email);
  button.focus();
  fireEvent.click(button);
}

// TEST: WEB-U-592
// WEB-U-592 (decided on 15 Dec 2026, WEB-U-273's rule): a shared key's "Who may use" person removed with its × while
// the × has the focus takes the × away; the next person's × takes the focus, or the previous one's when it was the last,
// and the "Add a person" picker when nobody is left, never the page. A focus elsewhere stays.
describe("WEB-U-592 removing a person from a shared key's list hands the focus on", () => {
  it("goes to the next person's ×, then the previous one's, then the picker", () => {
    render(<Chosen initial={["u-1", "u-2", "u-3"]} />);
    remove("bo@example.invalid");
    expect(x("cy@example.invalid")).toHaveFocus();
    remove("cy@example.invalid");
    expect(x("ana@example.invalid")).toHaveFocus();
    remove("ana@example.invalid");
    expect(screen.getByRole("button", { name: /^Add a person/ })).toHaveFocus();
  });

  it("leaves a focus that is elsewhere", () => {
    render(<Chosen initial={["u-1", "u-2"]} />);
    const elsewhere = screen.getByRole("button", { name: "Elsewhere" });
    elsewhere.focus();
    fireEvent.click(x("ana@example.invalid"));
    expect(
      screen.queryByRole("button", { name: "Remove ana@example.invalid" }),
    ).toBeNull();
    expect(elsewhere).toHaveFocus();
  });
});
