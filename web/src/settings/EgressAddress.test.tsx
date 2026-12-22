import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { siteOf } from "./egress-address";
import { RuleForm } from "./RuleForm";

afterEach(cleanup);

const WHOLE_SITE =
  "Only the site is kept: a rule covers the whole site, not one page of it.";

/** The note under the host field: what a pasted address lost. The form's own refusal line is another status. */
const note = () => screen.queryByText(/^Only the site|^The address's port/);

function form() {
  const putRule = vi.fn((host: string, rule: { ports: number[] }) =>
    Promise.resolve({ host, ...rule }),
  );
  const saved = vi.fn();
  render(
    <RuleForm
      item={null}
      api={{ putRule } as never}
      limit={100}
      onSaved={saved}
      onStale={() => Promise.resolve(undefined)}
      onClose={() => undefined}
    />,
  );
  const host = screen.getByLabelText("Host");
  return {
    putRule,
    host,
    ports: screen.getByLabelText("Ports"),
    paste: (text: string) =>
      fireEvent.paste(host, { clipboardData: { getData: () => text } }),
    save: () =>
      fireEvent.click(screen.getByRole("button", { name: "Save rule" })),
  };
}

// WEB-U-710 (found on 22 Dec 2026 as a new customer): Add a site refused a pasted "https://www.example.com/docs" with
// "Enter a host name or address"; the person had to take it apart by hand.
describe("WEB-U-710 Add a site takes a web address", () => {
  it.each([
    ["https://www.example.com/docs", "www.example.com", 443, true],
    ["  HTTPS://WWW.Example.com  ", "www.example.com", 443, false],
    ["https://www.example.com/", "www.example.com", 443, false],
    ["http://example.com?q=1", "example.com", 80, true],
    ["https://git.acme.lan:8443/team/repo#top", "git.acme.lan", 8443, true],
    ["https://name:word@example.com", "example.com", 443, true],
    ["https://[2606:4700::1111]:8443", "2606:4700::1111", 8443, false],
  ])("reads %s", (text, host, port, cut) => {
    expect(siteOf(text)).toEqual({ host, port, cut });
  });

  it.each([
    "www.example.com",
    "www.example.com/docs",
    "*.example.com",
    "10.0.0.5",
    "ftp://example.com/file",
    "javascript:alert(1)",
    "https://",
    "https://a b",
    "",
  ])("leaves %j as it is typed", (text) => {
    expect(siteOf(text)).toBeNull();
  });

  it("shows the host at once when an address is pasted, and says what is left out", () => {
    const { host, ports, paste, putRule } = form();
    paste("https://www.example.com/docs?key=synthetic-secret");
    expect(host).toHaveValue("www.example.com");
    expect(ports).toHaveValue("443");
    expect(note()).toHaveTextContent(WHOLE_SITE);
    expect(note()).toHaveAttribute("role", "status");
    // The rest may hold a secret: it is never repeated.
    expect(document.body).not.toHaveTextContent("synthetic-secret");
    expect(putRule).not.toHaveBeenCalled();
  });

  it("says nothing when nothing is left out, and leaves any other paste to the browser", () => {
    const { host, paste } = form();
    paste("https://www.example.com");
    expect(host).toHaveValue("www.example.com");
    expect(note()).toBeNull();
    expect(paste("*.example.com")).toBe(true);
  });

  it("stops the first Save of a typed address, so the host is seen before it is saved", async () => {
    const { host, save, putRule } = form();
    fireEvent.change(host, {
      target: { value: "https://www.example.com/docs" },
    });
    save();
    expect(host).toHaveValue("www.example.com");
    expect(note()).toHaveTextContent(WHOLE_SITE);
    expect(putRule).not.toHaveBeenCalled();
    save();
    await vi.waitFor(() => expect(putRule).toHaveBeenCalledTimes(1));
    expect(putRule.mock.calls[0]?.slice(0, 2)).toEqual([
      "www.example.com",
      { ports: [443], internal: false },
    ]);
  });

  it("takes the address's port into untouched ports, and says it when the ports were typed", () => {
    const { host, ports, paste } = form();
    paste("https://git.acme.lan:8443");
    expect(ports).toHaveValue("8443");
    expect(note()).toBeNull();
    fireEvent.change(ports, { target: { value: "443, 9000" } });
    paste("http://git.acme.lan/team");
    expect(host).toHaveValue("git.acme.lan");
    expect(ports).toHaveValue("443, 9000");
    expect(note()).toHaveTextContent(
      `${WHOLE_SITE} The address's port 80 is left out: add it to the ports if the site needs it.`,
    );
    // A later edit of the host takes the note away.
    fireEvent.change(host, { target: { value: "git.acme.la" } });
    expect(note()).toBeNull();
  });
});
