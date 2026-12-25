import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { I18nProvider } from "../i18n/I18nProvider";
import { frame } from "../test/frames";

import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";

/** What a hosted model answered inside its stream on 25 Dec 2026, to half a picture and to a cut voice message. */
const PICTURE =
  "input_image image_url could not parse image: unexpected end of file";
const SOUND = "We couldn't read the audio input.";

afterEach(() => localStorage.clear());

/** A run the model's server refused inside its stream, as the runtime reports it (LLM-U-061). */
function refused(said?: string) {
  const transcript = [
    frame(1, { type: "message.user", text: "Listen to it", attachments: [] }),
    frame(2, { type: "run.started", run_id: "r-1" }),
    frame(3, {
      type: "run.failed",
      run_id: "r-1",
      code: "provider_error",
      reason: "protocol",
      ...(said === undefined ? {} : { provider_message: said }),
    }),
  ].reduce(apply, emptyTranscript());
  return render(
    <I18nProvider>
      <TranscriptView transcript={transcript} />
    </I18nProvider>,
  ).container;
}
const outcome = (page: HTMLElement) => page.querySelector(".turn-outcome");
const NEXT = "Choose another model for the task, or ask an administrator.";

// WEB-U-773: the reason of the model's server is data: word for word, once, and named as its own.
describe("WEB-U-773 the server's reason for a refusal inside its stream", () => {
  it.each([PICTURE, SOUND])("reads word for word: %s", (said) => {
    const page = refused(said);
    expect(outcome(page)?.textContent).toBe(
      `The provider said: ${said} ${NEXT} Code: protocol`,
    );
    const quoted = [...page.querySelectorAll("bdi")];
    expect(quoted.map((words) => words.textContent)).toEqual([said]);
    // Nowhere else: not as a sentence of ours, nor in the run's summary.
    expect(page.textContent.split(said)).toHaveLength(2);
  });

  it.each([
    ["a sentence of ours", "The model provider refused the request"],
    ["an advice of ours", NEXT],
    ["a code of our server", "gateway.key_use_unrecorded 503"],
    ["a key of our catalogue", "fail.internal"],
    ["a placeholder of our catalogue", "{code} {model}"],
  ])("stays the server's when it looks like %s", (_, said) => {
    const page = refused(said);
    expect(outcome(page)?.textContent).toBe(
      `The provider said: ${said} ${NEXT} Code: protocol`,
    );
    expect(page.querySelector("bdi")).toHaveTextContent(said);
  });

  it("isn't translated, while the words around it are", async () => {
    localStorage.setItem("tensorquay-language", "fr");
    const page = refused(SOUND);
    await screen.findByText(/Le fournisseur a indiqué/);
    expect(page.querySelector("bdi")?.textContent).toBe(SOUND);
    expect(outcome(page)).not.toHaveTextContent("The provider said");
  });

  it("says our own sentence alone when the server gave no reason", () => {
    const page = refused();
    expect(page.querySelector("bdi")).toBeNull();
    expect(outcome(page)?.textContent).toBe(
      `The model provider refused the request. ${NEXT} Code: protocol`,
    );
  });
});
