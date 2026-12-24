import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { showModels } from "../test/models-app";
import { choose } from "../test/picker";
import { fakeRoutes, probeResult, route } from "../test/routes";

import { fieldsOf, type RoutesApi } from "./admin/routes";
import { fromDraft, toDraft } from "./route-copy";

/** Replaced by the harness once it renders (showModels). */
const router = vi.hoisted(() => ({ push: vi.fn<(href: string) => void>() }));
vi.mock("next/navigation", () => ({ useRouter: () => router }));
vi.mock("next/link", async () => {
  const { createElement } = await import("react");
  return {
    default: ({ href, children, ...rest }: Record<string, unknown>) =>
      createElement("a", { href, ...rest }, children as never),
  };
});

afterEach(() => window.history.replaceState(null, "", "/"));

const HEARS = "This model can hear";
const box = () => screen.getByRole("checkbox", { name: HEARS });
/** The route's own page, with its Advanced settings open or not. */
async function page(api: RoutesApi, name: string) {
  showModels(api, router, `/settings/models/${name}`);
  await screen.findByRole("group", { name: "Save or cancel" });
}
const save = () =>
  fireEvent.click(
    within(screen.getByRole("group", { name: "Save or cancel" })).getByRole(
      "button",
      { name: "Save" },
    ),
  );

// WEB-U-768: whether a model can hear is a setting of its own beside Image input, off until someone switches it on.
describe("WEB-U-768 the switch for a model that can hear", () => {
  it("is off, is saved when it is switched on, and is left out again when it is off", async () => {
    const fake = fakeRoutes({
      routes: [route("a", { protocol: "openai_responses" })],
      secrets: ["secrets/a"],
    });
    await page(fake.api, "a");
    expect(box()).not.toBeChecked();
    fireEvent.click(box());
    save();
    await waitFor(() => expect(fake.writes).toHaveLength(1));
    expect(fake.writes[0]?.fields).toMatchObject({ hearing: true });
  });

  it("keeps the setting through another change, and leaves an unset one out of the save", () => {
    const heard = fieldsOf(
      route("a", { protocol: "openai_responses", hearing: true }),
    );
    expect(fromDraft(toDraft("a", heard)).fields).toEqual(heard);
    const deaf = fieldsOf(route("b", { protocol: "openai_responses" }));
    expect(fromDraft(toDraft("b", deaf)).fields).not.toHaveProperty("hearing");
    expect(
      fromDraft({ ...toDraft("a", heard), hearing: false }).fields,
    ).not.toHaveProperty("hearing");
  });

  it("says which sound the protocol takes, and that Check route proves it", async () => {
    await page(
      fakeRoutes({ routes: [route("a")], secrets: ["secrets/a"] }).api,
      "a",
    );
    expect(box()).toHaveAccessibleDescription(
      "Sound files go to the model itself: WAV and MP3. Save, then run Check: it plays the model a few beeps.",
    );
    choose("Protocol", "Responses");
    expect(box()).toHaveAccessibleDescription(
      "Sound files go to the model itself: WAV, MP3, OGG and M4A. Save, then run Check: it plays the model a few beeps.",
    );
  });

  it("stands aside on Messages, which has no sound, and sends none", async () => {
    const fake = fakeRoutes({
      routes: [route("a", { hearing: true, max_output: 4096 })],
      secrets: ["secrets/a"],
    });
    await page(fake.api, "a");
    choose("Protocol", "Messages");
    expect(screen.queryByRole("checkbox", { name: HEARS })).toBeNull();
    expect(
      screen.getByText(
        "Messages can't carry sound, so a model reached over it can't hear.",
      ),
    ).toBeInTheDocument();
    save();
    await waitFor(() => expect(fake.writes).toHaveLength(1));
    expect(fake.writes[0]?.fields).not.toHaveProperty("hearing");
  });
});

// WEB-U-771: the way from a message that can't be heard leads to the switch itself.
describe("WEB-U-771 a link to the switch", () => {
  it("opens Advanced and puts the focus on the switch, changing nothing", async () => {
    window.history.replaceState(null, "", "/settings/models/a#hearing");
    await page(
      fakeRoutes({ routes: [route("a")], secrets: ["secrets/a"] }).api,
      "a",
    );
    await waitFor(() => expect(box()).toHaveFocus());
    // A click made together with the focus would show only once the page has drawn again.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    expect(box()).not.toBeChecked();
    expect(box().closest("details")).toHaveAttribute("open");
  });

  it("leaves Advanced closed without it", async () => {
    await page(
      fakeRoutes({ routes: [route("a")], secrets: ["secrets/a"] }).api,
      "a",
    );
    expect(box().closest("details")).not.toHaveAttribute("open");
  });
});

// WEB-U-769: Check route's two new steps, in words that name what is dropped.
describe("WEB-U-769 pictures and sound in Check route", () => {
  async function check(result: ReturnType<typeof probeResult>) {
    showModels(
      fakeRoutes({
        routes: [route("a")],
        secrets: ["secrets/a"],
        probes: { a: result },
      }).api,
      router,
    );
    await screen.findByRole("table", { name: "Model routes" });
    fireEvent.click(
      screen.getByRole("button", { name: /^More actions for route/ }),
    );
    fireEvent.click(screen.getByRole("menuitem", { name: /^Check route/ }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Run check" }));
    await within(dialog).findByRole("button", { name: "Run again" });
    return dialog;
  }
  const failure = (code: "pictures_not_seen" | "sound_not_heard") => ({
    code,
    status: null,
    excerpt: null,
  });

  it("says that pictures are dropped, and that text tasks work", async () => {
    const dialog = await check(
      probeResult("failed", {
        pictures: "failed",
        failure: failure("pictures_not_seen"),
      }),
    );
    expect(dialog).toHaveTextContent(
      "Text works, but the model didn't see the picture it was sent: its server leaves pictures out, or the model can't see. Turn Image input off, or try another protocol or model.",
    );
    expect(dialog).toHaveTextContent("Picture seenFailed");
    expect(dialog).not.toHaveTextContent("Sound heard");
  });

  it("says that sound is dropped, and that text tasks work", async () => {
    const dialog = await check(
      probeResult("failed", {
        pictures: "passed",
        sound: "failed",
        failure: failure("sound_not_heard"),
      }),
    );
    expect(dialog).toHaveTextContent(
      "Text works, but the model didn't hear the sound it was sent: its server leaves sound out, or the model can't hear. Turn This model can hear off, or try another protocol or model.",
    );
    expect(dialog).toHaveTextContent("Picture seenPassed");
    expect(dialog).toHaveTextContent("Sound heardFailed");
  });

  it("shows why the server refused the sound inside its stream, as the server's answer", async () => {
    const said = "We couldn't read the audio input. <b>400</b> {model}";
    const dialog = await check(
      probeResult("failed", {
        sound: "failed",
        failure: { code: "upstream_error", status: null, excerpt: said },
      }),
    );
    const answer = within(dialog).getByRole("group", {
      name: "The server’s answer",
    });
    expect(answer.textContent).toBe(said);
    expect(answer.children).toHaveLength(0);
    // A refusal, not an answer the gateway couldn't read (protocol_error).
    expect(dialog).toHaveTextContent(
      "The check failed. The server returned an error.",
    );
    // Once: never a sentence of ours; and no status is made up.
    expect(dialog.textContent.split(said)).toHaveLength(2);
    expect(dialog).not.toHaveTextContent(/Status \d/);
  });

  it("says that the server refused when it gave no reason", async () => {
    const dialog = await check(
      probeResult("failed", {
        sound: "failed",
        failure: { code: "upstream_error", status: null, excerpt: null },
      }),
    );
    expect(dialog).toHaveTextContent(
      "The check failed. The server returned an error.",
    );
    expect(dialog).toHaveTextContent("Sound heardFailed");
    expect(
      within(dialog).queryByRole("group", { name: "The server’s answer" }),
    ).toBeNull();
  });

  it("has no line for what wasn't asked", async () => {
    const dialog = await check(probeResult());
    expect(dialog).not.toHaveTextContent("Picture seen");
    expect(dialog).not.toHaveTextContent("Sound heard");
  });
});
