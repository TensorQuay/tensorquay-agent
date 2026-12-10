import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { useAttachments } from "../files/use-attachments";
import en from "../i18n/locales/en.json";
import type { Upload } from "../protocol/generated/api";
import { conversationId } from "../test/frames";

import { Composer } from "./Composer";
import type { Transcript } from "./types";

const idle: Transcript["run"] = { id: null, status: "idle" };
const stored = (_id: string, file: File) =>
  Promise.resolve<Upload>({
    path: `uploads/${file.name}`,
    name: file.name,
    size: file.size,
  });
const file = (name: string) => new File(["a"], name, { type: "text/plain" });

function Harness({
  onSend,
  upload = stored,
  task = conversationId,
  run = idle,
  held = false,
  files = true,
  filesAlone = true,
}: {
  onSend: (text: string) => Promise<boolean>;
  upload?: typeof stored;
  task?: string | null;
  run?: Transcript["run"];
  held?: boolean;
  files?: boolean;
  filesAlone?: boolean;
}) {
  const attachments = useAttachments(task, upload);
  return (
    <Composer
      run={run}
      sandbox="ready"
      sending={false}
      cancelling={false}
      onStop={() => Promise.resolve()}
      onSend={onSend}
      filesAlone={filesAlone}
      {...(files ? { attachments } : {})}
      {...(held
        ? {
            held: {
              held: [],
              dropped: [],
              me: "user-example",
              canCancel: () => true,
              notice: null,
              onCancel: () => undefined,
              onSendAgain: () => undefined,
            },
          }
        : {})}
    />
  );
}
const send = () => screen.getByRole("button", { name: "Send" });
const attach = (...names: string[]) =>
  fireEvent.change(screen.getByLabelText("Choose files to attach"), {
    target: { files: names.map(file) },
  });
const type = (text: string) =>
  fireEvent.change(screen.getByRole("textbox", { name: "Message" }), {
    target: { value: text },
  });

// WEB-U-566 (the owner's ask of 10 Dec 2026): a file or a photo is a message by itself. A message's text can't be
// empty (the API's and the protocol's rule), so Send carries one standard line in the person's language.
describe("WEB-U-566 files alone can be sent", () => {
  it("sends one attached file with nothing typed, as the standard line", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    render(<Harness onSend={onSend} />);
    expect(send()).toBeDisabled();
    attach("photo.png");
    await waitFor(() => expect(send()).toBeEnabled());
    fireEvent.click(send());
    await waitFor(() => expect(onSend).toHaveBeenCalledTimes(1));
    expect(onSend).toHaveBeenCalledWith("See what I've attached.");
  });

  // One line for one file and for several: a New task retry after the files changed is then the same message, never
  // a second task (the review of 10 Dec 2026).
  it("says the same for several, and sends on Enter from the empty box", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    render(<Harness onSend={onSend} />);
    attach("a.txt", "b.txt");
    await waitFor(() => expect(send()).toBeEnabled());
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Message" }), {
      key: "Enter",
    });
    await waitFor(() =>
      expect(onSend).toHaveBeenCalledWith("See what I've attached."),
    );
  });

  it("sends the person's own words when there are some, and only spaces count as nothing typed", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    render(<Harness onSend={onSend} />);
    attach("a.txt");
    await waitFor(() => expect(send()).toBeEnabled());
    type("Summarise this");
    fireEvent.click(send());
    await waitFor(() => expect(onSend).toHaveBeenCalledWith("Summarise this"));
    type("   ");
    fireEvent.click(send());
    await waitFor(() =>
      expect(onSend).toHaveBeenLastCalledWith("See what I've attached."),
    );
  });

  it("waits for an upload in progress and refuses a failed one, as with text", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    let finish: (upload: Upload) => void = () => undefined;
    const slow = () =>
      new Promise<Upload>((resolve) => {
        finish = resolve;
      });
    const { unmount } = render(<Harness onSend={onSend} upload={slow} />);
    attach("big.bin");
    await waitFor(() => expect(screen.getByText("big.bin")).toBeVisible());
    expect(send()).toBeDisabled();
    fireEvent.submit(screen.getByRole("form", { name: "Message composer" }));
    expect(onSend).not.toHaveBeenCalled();
    finish({ path: "uploads/big.bin", name: "big.bin", size: 1 });
    await waitFor(() => expect(send()).toBeEnabled());
    unmount();
    render(
      <Harness
        onSend={onSend}
        upload={() => Promise.reject(new Error("upload failed"))}
      />,
    );
    attach("bad.bin");
    await waitFor(() =>
      expect(
        screen.getByText(en.messages["attach.removeFailed"]),
      ).toBeVisible(),
    );
    expect(send()).toBeDisabled();
    fireEvent.submit(screen.getByRole("form", { name: "Message composer" }));
    expect(onSend).not.toHaveBeenCalled();
  });

  it("sends New task's held files alone: they upload once the task exists", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    render(<Harness onSend={onSend} task={null} />);
    attach("brief.pdf");
    await waitFor(() => expect(send()).toBeEnabled());
    fireEvent.click(send());
    await waitFor(() =>
      expect(onSend).toHaveBeenCalledWith("See what I've attached."),
    );
  });

  it("offers Send after this for a file alone while the agent works", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    render(
      <Harness
        onSend={onSend}
        held
        run={{ id: "run-example", status: "running" }}
      />,
    );
    expect(
      screen.queryByRole("button", { name: "Send after this" }),
    ).toBeNull();
    attach("late.txt");
    const after = await screen.findByRole("button", {
      name: "Send after this",
    });
    fireEvent.click(after);
    await waitFor(() =>
      expect(onSend).toHaveBeenCalledWith("See what I've attached."),
    );
  });

  it("still needs words where files can't be attached, and says only that", () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    render(<Harness onSend={onSend} files={false} />);
    expect(send()).toBeDisabled();
    fireEvent.pointerEnter(send().parentElement as HTMLElement);
    expect(document.querySelector(".action-tooltip")).toHaveTextContent(
      en.messages["composer.sendEmptyTip"],
    );
  });

  // While the box answers a team lead's question, the answer takes words only: a file alone there would send the
  // standard line as the person's answer and leave the file behind (the review of 10 Dec 2026).
  it("still needs words where files alone can't be sent", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    render(<Harness onSend={onSend} filesAlone={false} />);
    attach("photo.png");
    await screen.findByText("photo.png");
    expect(send()).toBeDisabled();
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Message" }), {
      key: "Enter",
    });
    expect(onSend).not.toHaveBeenCalled();
    type("Yes, go on");
    fireEvent.click(send());
    await waitFor(() => expect(onSend).toHaveBeenCalledWith("Yes, go on"));
  });

  it("keeps the same line in every language's catalogue", async () => {
    for (const name of [
      "es",
      "fr",
      "ja",
      "ko",
      "ms",
      "ta",
      "th",
      "vi",
      "zh-Hans",
    ]) {
      const catalogue = (await import(`../i18n/locales/${name}.json`)) as {
        default: { messages: Record<string, string> };
      };
      const line = catalogue.default.messages["composer.filesOnly"];
      expect(line).toBeTruthy();
      expect(line).not.toContain("{");
    }
  });
});
