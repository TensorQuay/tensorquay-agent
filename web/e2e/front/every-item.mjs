import { randomUUID } from "node:crypto";

/**
 * One history with every kind of item a transcript can hold, each with words too long for a phone and without a space:
 * a file's name, an address, a watcher's, a task's and a model's name (WEB-E2E-269).
 */
export const EVERY_ITEM = "Show every kind of item";

const FILE =
  "Quarterly_report_with_a_very_long_name_and_no_space_anywhere_in_it_2026_final_version.html";
const ADDRESS = `https://files.example.org/${"a-part-of-a-path-".repeat(8)}end?token=${"x".repeat(60)}`;
const NAME = "a_name_with_no_space_that_is_longer_than_a_phone_is_wide";
const HOST = `${"a-long-host-name-".repeat(3)}x.${"another-long-part-".repeat(3)}x.example.org`;
const PERSON = {
  id: "0195d8c0-0000-7000-8000-000000000001",
  name: `${"a.person.with.a.long.address.".repeat(2)}x@company-with-a-long-name.example.org`,
};

const TEXT = `Reading ${ADDRESS}

# ${FILE}

- ${FILE}
  - ${ADDRESS}

> ${ADDRESS}

\`${FILE}\` **${FILE}** [${ADDRESS}](${ADDRESS})

\`\`\`python
value = "${"z".repeat(300)}"
\`\`\`

| ${"Column | ".repeat(12)}
| ${"--- | ".repeat(12)}
| ${"long words here | ".repeat(12)}

| Name | Address |
| --- | --- |
| ${FILE} | ${ADDRESS} |
`;

const says = (text) => ({ type: "text.delta", text });

/** A finished call: its events in order, with `during` between its start and its end. */
function call(name, args, options = {}) {
  const {
    output,
    content = "done",
    status = "ok",
    during = () => [],
  } = options;
  const id = randomUUID();
  return [
    { type: "tool.call", call_id: id, name, arguments: args },
    { type: "tool.start", call_id: id },
    ...during(id),
    ...(output
      ? [
          {
            type: "tool.output",
            call_id: id,
            chunk: 0,
            last: true,
            data: output,
          },
        ]
      : []),
    {
      type: "tool.end",
      call_id: id,
      status,
      duration_ms: 900,
      exit_code: status === "ok" ? 0 : 1,
    },
    {
      type: "tool.result",
      call_id: id,
      status,
      content,
      ...(options.target ? { target: options.target } : {}),
    },
  ];
}

const written = (path) =>
  call(
    "write_file",
    { path, content: "x" },
    { content: "created, 7 bytes\nadded: 1 lines\nremoved: 0 lines" },
  );

const calls = () => [
  ...call(
    "shell",
    { command: `curl -L ${ADDRESS} -o ${FILE}` },
    { output: `${"o".repeat(400)}\n` },
  ),
  ...call(
    "shell",
    { command: `python3 ${FILE}` },
    { status: "error", output: "e".repeat(300), content: "failed" },
  ),
  ...call("read_file", { path: FILE }, { content: "t".repeat(300) }),
  ...call("grep", { pattern: ADDRESS, path: FILE }),
  ...call("web_fetch", { url: ADDRESS }),
  ...call("web_search", { query: FILE }),
  ...call("git_push", { branch: NAME, remote: ADDRESS }),
  ...call("mcp__books__a_tool_with_a_very_long_name_indeed", { what: ADDRESS }),
  ...call(
    "computer",
    { action: "open", url: ADDRESS },
    { target: { role: "button", name: NAME } },
  ),
  ...call(
    "shell",
    { command: "df" },
    { during: (id) => [{ type: "workspace.full", call_id: id }] },
  ),
];

const notices = [
  {
    type: "watcher.started",
    watcher: "w1",
    command: `tail -F ${ADDRESS}`,
  },
  { type: "budget.warning", budget: "steps", used: 90, limit: 100 },
  {
    type: "route.fallback",
    from: NAME,
    to: `another_${NAME}`,
    reason: "provider_error",
  },
  {
    type: "provider.retry",
    attempt: 1,
    delay_ms: 2000,
    reason: "provider_error",
  },
  {
    type: "mcp.server",
    name: "long_connector_n",
    state: "disabled",
    tools: 0,
    reason: "unreachable",
  },
  {
    type: "context.loaded",
    instructions: [{ path: FILE, truncated: true }],
    skills: [],
    skipped: [{ folder: NAME, reason: "unreadable", tier: "user" }],
  },
  {
    type: "compaction",
    version: 1,
    source: "model",
    through_seq: 3,
    summary: {
      goal: ADDRESS,
      decisions: [FILE],
      done: [FILE],
      key_paths: [FILE],
      open_errors: [ADDRESS],
      pending: [FILE],
    },
  },
  {
    type: "decision.fallback",
    engine: NAME,
    point: "before_step",
    reason: "timeout",
  },
  {
    type: "watcher.ended",
    watcher: "w1",
    reason: "exited",
    status: "exit code 1",
  },
];

/** The turns: what each was asked with, what it did, and how it ended. */
const turns = () => [
  { events: [{ type: "reasoning.delta", text: ADDRESS }, says(TEXT)] },
  { events: [says("The steps."), ...calls(), says("Done.")] },
  // One file made: its name stands in the line under the answer.
  { events: [...written(FILE), says("Written.")] },
  { events: [...notices, says("Noted.")] },
  {
    message: {
      attachments: ["pdf", "png", "ogg"].map(
        (end) => `uploads/${FILE.replace("html", end)}`,
      ),
    },
    events: [says("Got them.")],
  },
  {
    message: { origin: { kind: "watcher", watcher: NAME } },
    events: [says("Woken.")],
  },
  {
    message: {
      origin: { kind: "task", hop: 1, task: randomUUID(), title: FILE },
    },
    events: [says("Read.")],
  },
  { message: { team_wake: { after: 1 } }, events: [says("Team.")] },
  {
    message: { channel_wake: { after: 1, channel: randomUUID() } },
    events: [says("Channel.")],
  },
  {
    message: {
      lead_brief: {
        role: "bookkeeper",
        workspace: "own_copy",
        brief: {
          objective: ADDRESS,
          output: ADDRESS,
          sources: ADDRESS,
          boundaries: FILE,
        },
      },
    },
    events: [says("Briefed.")],
  },
  {
    events: [],
    end: {
      type: "run.failed",
      code: "provider_error",
      reason: "provider_error 400",
      provider_message: `The provider says ${ADDRESS}`,
    },
  },
  {
    events: call("shell", { command: ADDRESS }),
    end: { type: "run.cancelled" },
  },
];

/** The turns' frames, and one more run that is still in its first step. */
export function everyItemFrames(frame) {
  let seq = 0;
  const frames = [];
  const start = Date.now() - 600_000;
  const put = (run, event, step) => {
    seq += 1;
    frames.push({
      ...frame(seq, event),
      run_id: run,
      step,
      ts: new Date(start + seq * 1000).toISOString(),
    });
  };
  const all = [...turns(), { events: [says(`Now ${ADDRESS}`)], open: true }];
  for (const [index, turn] of all.entries()) {
    const run = `run-${index + 1}`;
    put(
      run,
      { type: "message.user", text: ADDRESS, attachments: [], ...turn.message },
      null,
    );
    put(run, { type: "run.started", run_id: run }, null);
    put(run, { type: "step.started", step: 1, attempt: 1 }, 1);
    for (const event of turn.events) put(run, event, 1);
    if (turn.open) continue;
    put(run, { type: "step.completed", step: 1, duration_ms: 900 }, 1);
    const end = turn.end ?? { type: "run.completed" };
    put(run, { ...end, run_id: run }, null);
  }
  return { frames, runs: all.length };
}

/** What is never in the recorded history: a refused address, keys, and what people did at the task's screen. */
export function everyLiveFrame(run) {
  const key = {
    run_id: run,
    step: null,
    sender_id: PERSON.id,
    name: "A_KEY_WITH_A_VERY_LONG_NAME_THAT_HAS_NO_SPACE_IN_IT",
    host: HOST,
    port: 443,
  };
  const at = new Date().toISOString();
  const screen = { type: "screen.notice", by: PERSON, at, after_seq: 1 };
  return [
    {
      type: "error",
      code: "egress_denied",
      retryable: false,
      message: "Internal proxy diagnostic.",
      target: { host: HOST, port: 443 },
    },
    { type: "host_key.used", ...key },
    { type: "host_key.refused", ...key, outcome: "expired" },
    { ...screen, kind: "screen.taken_over" },
    { ...screen, kind: "screen.handed_back", seconds: 5, ended: "hand_back" },
    { ...screen, kind: "screen.signed_out" },
    { ...screen, kind: "screen.sign_out_failed", reason: "unconfirmed" },
  ];
}

/** A message that was never sent, as the gateway keeps it. */
export const unsentMessage = () => ({
  id: randomUUID(),
  text: ADDRESS,
  author: { id: PERSON.id, email: PERSON.name },
  attachments: [`uploads/${FILE}`],
  created_at: new Date().toISOString(),
  state: "dropped",
  reason: "runtime_start_failed",
});
