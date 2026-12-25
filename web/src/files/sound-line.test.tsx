import { readFileSync } from "node:fs";

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { Model } from "../protocol/generated/api";
import { conversationId } from "../test/frames";
import { fakeGateway, me } from "../test/workspaces";
import { Composer } from "../transcript/Composer";

import { SOUND_NAMES } from "./sound";
import { useAttachments } from "./use-attachments";

afterEach(() => vi.unstubAllGlobals());

const model = (name: string, extra: Partial<Model> = {}): Model => ({
  name,
  display_name: `Model ${name.toUpperCase()}`,
  description: null,
  verified: true,
  model: `${name}-model`,
  protocol: "openai_responses",
  context_window: null,
  vision: true,
  native_tools: true,
  reasoning: null,
  runs_on: { where: "hosted", provider: null },
  ...extra,
});

function Box({ route }: { route: string }) {
  const attachments = useAttachments(conversationId, (_id, file) =>
    Promise.resolve({
      path: `uploads/${file.name}`,
      name: file.name,
      size: file.size,
    }),
  );
  return (
    <Composer
      run={{ id: null, status: "idle" }}
      sandbox="ready"
      sending={false}
      cancelling={false}
      onStop={() => Promise.resolve()}
      onSend={() => Promise.resolve(true)}
      attachments={attachments}
      route={route}
    />
  );
}

/** The box of a task on `models[0]`, for a member or an administrator, with `files` attached. */
async function show(
  models: Model[],
  files: string[],
  role: "admin" | "member" = "member",
) {
  const gateway = fakeGateway({
    "GET /api/v1/auth/me": () => Response.json({ ...me, role }),
    "GET /api/v1/models": () => Response.json({ items: models }),
  });
  vi.stubGlobal("fetch", gateway.fetch);
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  // The app's own frame has read who is signed in before any message box is there.
  cache.setQueryData(["session"], { ...me, role });
  render(
    <QueryClientProvider client={cache}>
      <Box route={models[0]?.name ?? ""} />
    </QueryClientProvider>,
  );
  fireEvent.change(screen.getByLabelText("Choose files to attach"), {
    target: { files: files.map((name) => new File(["a"], name)) },
  });
  await screen.findByText(files[0] ?? "");
  return gateway;
}
/** What is said over the box; the chips and the box's own words are not it. */
const line = () => document.querySelector(".sound-line");
const said = () => waitFor(() => expect(line()).not.toBeNull());
/** Long enough for the line's code and the models to have come. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 100));

// WEB-U-770: a sound file for a model that can't hear it is said before the message goes, with what to do.
describe("WEB-U-770 a sound file and the task's model", () => {
  it.each([
    "voice.ogg",
    "VOICE.OGA",
    "a.opus",
    "a.mp3",
    "a.wav",
    "a.m4a",
    "a.flac",
    // Formats no model is sent: the agent gets a file it can't hear all the same.
    "memo.AMR",
    "a.aac",
    "voice.weba",
    "a.mka",
    "a.mpga",
  ])("says that the model isn't set to hear %s", async (name) => {
    await show([model("a")], [name]);
    await said();
    expect(line()).toHaveTextContent(
      "Model A isn't set to hear sound. The agent gets the file, but not what is in it. An administrator can switch it on in Settings > Models.",
    );
    expect(screen.queryByRole("link")).toBeNull();
  });

  it("names the models that hear this file", async () => {
    await show(
      [
        model("a"),
        model("b", { hearing: true }),
        // Chat Completions takes WAV and MP3 only, Messages nothing.
        model("c", { hearing: true, protocol: "openai_chat" }),
        model("d", { hearing: true, protocol: "anthropic_messages" }),
      ],
      ["voice.ogg"],
    );
    await said();
    expect(line()).toHaveTextContent(
      "Model A isn't set to hear sound. The agent gets the file, but not what is in it. Choose a model that hears it: Model B.",
    );
  });

  it("leads an administrator to the model's own switch, in a tab of its own", async () => {
    await show([model("a.b c")], ["voice.ogg"], "admin");
    const link = await screen.findByRole("link", {
      name: "Open the settings of Model A.B C (opens in a new tab)",
    });
    // The message and its files stay where they are.
    expect(link).toHaveAttribute("target", "_blank");
    expect(link).toHaveAttribute("href", "/settings/models/a.b%20c#hearing");
  });

  it("offers no switch on Messages, which carries no sound", async () => {
    await show(
      [model("a", { protocol: "anthropic_messages" })],
      ["voice.ogg"],
      "admin",
    );
    await said();
    expect(line()).toHaveTextContent(
      "Model A is reached over Messages, which can't carry sound. The agent gets the file, but not what is in it. Ask an administrator for a model that hears.",
    );
    expect(screen.queryByRole("link")).toBeNull();
  });

  it.each([
    ["openai_chat", "voice.ogg", "OGG"],
    ["openai_chat", "voice.m4a", "M4A"],
    ["openai_responses", "voice.flac", "FLAC"],
    ["openai_responses", "memo.amr", "AMR"],
    ["openai_responses", "voice.aac", "AAC"],
    ["openai_responses", "voice.weba", "WEBA"],
    ["openai_responses", "a.mka", "MKA"],
    ["openai_chat", "book.m4b", "M4A"],
  ] as const)(
    "a model that hears on %s doesn't take %s as it is",
    async (protocol, name, kind) => {
      await show([model("a", { hearing: true, protocol })], [name]);
      await said();
      expect(line()).toHaveTextContent(
        `Model A doesn't take ${kind} sound. Attach it as WAV or MP3, or the agent has to convert it first.`,
      );
    },
  );

  it.each([
    ["openai_chat", "voice.wav"],
    ["openai_chat", "voice.MP3"],
    ["openai_chat", "a.mpga"],
    ["openai_responses", "a.mpga"],
    ["openai_responses", "voice.ogg"],
    ["openai_responses", "voice.m4a"],
    ["openai_responses", "voice.opus"],
    ["openai_responses", "book.m4b"],
    ["openai_responses", "voice.wav"],
    ["openai_responses", "voice.mp3"],
  ] as const)("says nothing on %s with %s", async (protocol, name) => {
    await show([model("a", { hearing: true, protocol })], [name]);
    await settle();
    expect(line()).toBeNull();
  });

  it("knows a sound by the same endings as the agent's side", () => {
    const rust = readFileSync("../crates/tqa-tools/src/sound.rs", "utf8");
    const list = /const SOUND_NAMES: \[&str; (\d+)\] = \[([^\]]*)\]/.exec(rust);
    const names = [...(list?.[2] ?? "").matchAll(/"([^"]+)"/g)].map(
      (found) => found[1],
    );
    expect(names).toHaveLength(Number(list?.[1]));
    expect([...SOUND_NAMES].sort()).toEqual(names.sort());
  });

  it("says nothing for files that aren't sound, and asks nothing for them", async () => {
    const gateway = await show(
      [model("a")],
      ["report.pdf", "ogg", "notes.mp3.txt"],
    );
    await settle();
    expect(line()).toBeNull();
    expect(gateway.fetch).not.toHaveBeenCalled();
  });

  it("goes with the file", async () => {
    await show([model("a")], ["voice.ogg"]);
    await said();
    fireEvent.click(screen.getByRole("button", { name: "Remove voice.ogg" }));
    await waitFor(() => expect(line()).toBeNull());
  });

  it("goes once the switch is on, when the person comes back to the tab", async () => {
    const models = [model("a")];
    await show(models, ["voice.ogg"], "admin");
    await said();
    models[0] = model("a", { hearing: true });
    document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
    await waitFor(() => expect(line()).toBeNull());
  });
});
