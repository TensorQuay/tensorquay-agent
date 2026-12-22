/**
 * Three finished turns at fixed moments, recorded at once (WEB-E2E-200): one stopped two days before, one answered the
 * evening before, one answered this morning, as a reader in Singapore on 18 December 2026 sees them.
 */
export const TIMED_TURNS = "Show the times of three turns";

const file = (id, path, content) => [
  { type: "step.started", step: 1, attempt: 1 },
  {
    type: "tool.call",
    call_id: id,
    name: "write_file",
    arguments: { path, content: "x" },
  },
  { type: "tool.start", call_id: id },
  {
    type: "tool.end",
    call_id: id,
    status: "ok",
    duration_ms: 900,
    exit_code: null,
  },
  { type: "tool.result", call_id: id, status: "ok", content },
  { type: "step.completed", step: 1, duration_ms: 1200 },
];
const says = (text) => [
  { type: "step.started", step: 2, attempt: 1 },
  { type: "text.delta", text },
  { type: "step.completed", step: 2, duration_ms: 1200 },
];

/** The turns' frames, each turn's spread evenly from its message to its end. */
export function timedFrames(frame) {
  const turns = [
    {
      run: "run-1",
      from: "2026-12-16T18:20:00+08:00",
      to: "2026-12-16T18:21:00+08:00",
      asked: "Pull last week's sales from the Ledger.",
      events: [],
      end: { type: "run.cancelled" },
    },
    {
      run: "run-2",
      from: "2026-12-17T22:10:00+08:00",
      to: "2026-12-17T22:14:00+08:00",
      asked: "Make a one-page summary of them for Monday.",
      events: [
        ...file(
          "t-1",
          "sales-week-50.md",
          "created, 900 bytes\nadded: 40 lines\nremoved: 0 lines",
        ),
        ...says(
          "Done: one page, with the three regions and the top ten products.",
        ),
      ],
      end: { type: "run.completed" },
    },
    {
      run: "run-3",
      from: "2026-12-18T10:42:00+08:00",
      to: "2026-12-18T10:47:00+08:00",
      asked: "Add the returns as a column, please.",
      events: [
        ...file(
          "t-2",
          "sales-week-50.md",
          "updated, 990 bytes\nadded: 4 lines\nremoved: 1 lines",
        ),
        ...says("Added a Returns column; the totals now net them out."),
      ],
      end: { type: "run.completed" },
    },
  ];
  let seq = 0;
  return turns.flatMap(({ run, from, to, asked, events, end }) => {
    const all = [
      { type: "message.user", text: asked, attachments: [] },
      { type: "run.started", run_id: run },
      ...events,
      { ...end, run_id: run },
    ];
    const [start, stop] = [Date.parse(from), Date.parse(to)];
    return all.map((event, index) => ({
      ...frame((seq += 1), event),
      run_id: index === 0 ? null : run,
      step: "step" in event ? event.step : null,
      ts: new Date(
        start + ((stop - start) * index) / (all.length - 1),
      ).toISOString(),
    }));
  });
}
