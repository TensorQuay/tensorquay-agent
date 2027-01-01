import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import { english as t } from "../i18n/translate";
import type { User } from "../protocol/generated/api";
import { LIMITS } from "../test/user";

import type {
  SandboxListing,
  SandboxRow,
  SandboxesApi,
} from "./admin/sandboxes";
import { SandboxesSettings, stopRefusal } from "./SandboxesSettings";

// The Sandboxes page (the Sandboxes page design note, §4): its states, each row's resources, Stop now and its results,
// and the privacy rule (nothing of a task but its id reaches the page): WEB-U-486, 487 and 488.

const NOW = Date.parse("2026-11-17T01:26:00Z");
const admin: User = {
  id: "0195d8c0-0000-7000-8000-000000000001",
  email: "admin@example.invalid",
  role: "admin",
  internet: "none",
  limits: LIMITS,
  features: { agent_teams: false },
};
const member: User = {
  ...admin,
  id: "0195d8c0-0000-7000-8000-000000000009",
  role: "member",
};

const GIB = 2 ** 30;

function row(
  overrides: Partial<SandboxRow> & { conversation_id: string },
): SandboxRow {
  return {
    owner: {
      id: "0195d8c0-0000-7000-8000-0000000000b1",
      email: "ben@example.org",
    },
    environment: { name: "minimal", display_name: "Minimal", desktop: false },
    state: "idle",
    started_at: "2026-11-17T00:12:00Z",
    last_activity_at: "2026-11-17T01:20:00Z",
    stops_at: "2026-11-17T01:30:00Z",
    kept_on: false,
    watching: false,
    watchers: 0,
    size: { cpu_millicores: 2000, memory_bytes: 4 * GIB, pids: 512 },
    usage: { cpu_millicores: 200, memory_bytes: 0.4 * GIB, pids: 7 },
    can_stop: true,
    stop_refusal: null,
    screen_held: false,
    backend: "docker",
    ...overrides,
  };
}

/** The design note's fixture: four sandboxes of three people, one working, one starting, one idle, one kept on. */
const WORKING = row({
  conversation_id: "0195d8c0-0000-7000-8000-00000000c001",
  state: "working",
  stops_at: null,
  can_stop: false,
  stop_refusal: "working",
  usage: { cpu_millicores: 1400, memory_bytes: 3.1 * GIB, pids: 40 },
  size: { cpu_millicores: 2000, memory_bytes: 4 * GIB, pids: 512 },
});
const STARTING = row({
  conversation_id: "0195d8c0-0000-7000-8000-00000000c002",
  owner: {
    id: "0195d8c0-0000-7000-8000-0000000000b2",
    email: "cho@example.org",
  },
  state: "starting",
  stops_at: null,
  usage: null,
  can_stop: false,
  stop_refusal: "starting",
});
const IDLE = row({ conversation_id: "0195d8c0-0000-7000-8000-00000000c003" });
const KEPT = row({
  conversation_id: "0195d8c0-0000-7000-8000-00000000c004",
  owner: { id: admin.id, email: admin.email },
  environment: { name: "desktop", display_name: "Desktop", desktop: true },
  kept_on: true,
  stops_at: "2026-11-17T08:12:00Z",
});

function listing(overrides: Partial<SandboxListing> = {}): SandboxListing {
  const items = overrides.items ?? [WORKING, STARTING, IDLE, KEPT];
  return {
    backend: "docker",
    limits: {
      slots: 6,
      per_user: 4,
      desktops: 2,
      idle_seconds: 600,
      max_lifetime_seconds: 28_800,
    },
    totals: {
      in_use: items.length,
      starting: items.filter((item) => item.state === "starting").length,
      working: items.filter((item) => item.state === "working").length,
      idle: items.filter((item) => item.state === "idle").length,
      stopping: 0,
      desktops: items.filter((item) => item.environment.desktop).length,
      waiting: 0,
      reserved: { cpu_millicores: 8000, memory_bytes: 16 * GIB },
      usage: {
        cpu_millicores: 1800,
        memory_bytes: 3.9 * GIB,
        measured_at: "2026-11-17T01:26:05Z",
      },
    },
    items,
    next_after: null,
    left_behind: [],
    ...overrides,
  };
}

function fake(
  answers: SandboxListing[] | Error,
  stop = vi.fn<SandboxesApi["stop"]>(),
) {
  const pages = Array.isArray(answers) ? [...answers] : [];
  const api: SandboxesApi = {
    sandboxes: vi.fn(() => {
      if (!Array.isArray(answers)) return Promise.reject(answers);
      const next = pages.length > 1 ? pages.shift() : pages[0];
      return next
        ? Promise.resolve(next)
        : Promise.reject(new Error("no answer"));
    }),
    stop,
  };
  return api;
}

function show(api: SandboxesApi, me: User = admin) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  render(
    <QueryClientProvider client={cache}>
      <SandboxesSettings me={me} api={api} clock={() => NOW} />
    </QueryClientProvider>,
  );
  return cache;
}

/** The summary under the page's name, once it reads `text` (its clauses are spans, joined by " · "). */
async function summaryLine(text: string) {
  return waitFor(() => {
    const line = document.querySelector<HTMLElement>(".sandboxes-headline");
    expect(line).toHaveTextContent(text, { normalizeWhitespace: false });
    expect(line!.textContent).toBe(text);
    return line!;
  });
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("WEB-U-486 the Sandboxes page's states", () => {
  // A Use cell without a measure (the 140 review, 18 Nov 2026): a starting sandbox shows only what's set aside, muted,
  // on one line; a running one the sampler couldn't read says "Use not measured" once, then what's set aside.
  it("shows what's set aside for a sandbox without a measure, never Use not measured twice", async () => {
    show(fake([listing()]));
    const table = await screen.findByRole("table", {
      name: "Running sandboxes",
    });
    const useOf = (state: RegExp) =>
      within(table)
        .getAllByRole("row")
        .find((row) => state.test(row.textContent ?? ""))!
        .querySelectorAll("td")[3]!;
    // Its size, the same shape as the others' use (reviewed on 18 Nov 2026): "2 cores · 4 GB set aside", muted.
    const starting = useOf(/Starting/);
    expect(starting.querySelector(".sandboxes-use")).toHaveClass("muted");
    expect(
      [...starting.querySelectorAll(".sandboxes-use > span")].map(
        (part) => part.textContent,
      ),
    ).toEqual(["2 cores", "4 GB set aside"]);
    expect(starting).not.toHaveTextContent("Use not measured");
  });

  it("says Use not measured once for a running sandbox whose sample failed, then what's set aside", async () => {
    show(fake([listing({ items: [{ ...WORKING, usage: null }] })]));
    const table = await screen.findByRole("table", {
      name: "Running sandboxes",
    });
    const cell = within(table)
      .getAllByRole("row")[1]!
      .querySelectorAll("td")[3]!;
    expect(cell).toHaveTextContent(/^Use not measured2 cores · 4 GB$/);
    expect(cell.textContent?.match(/Use not measured/g)).toHaveLength(1);
  });

  // Five columns and the ⋯, to fit a 600 px area as a table (decided on 18 Nov 2026): CPU over memory in one Use
  // cell, Started in Last activity's tooltip.
  it("is five columns and the ⋯: Use holds CPU over memory, Last activity names the start", async () => {
    show(fake([listing()]));
    const table = await screen.findByRole("table", {
      name: "Running sandboxes",
    });
    expect(
      within(table)
        .getAllByRole("columnheader")
        .map((header) => header.textContent),
    ).toEqual([
      "Owner",
      "State",
      "Environment",
      "Use",
      "Last activity",
      "Actions",
    ]);
    const working = within(table).getAllByRole("row")[1]!;
    const use = within(working).getAllByRole("cell")[3]!;
    expect(
      [...use.querySelectorAll(".sandboxes-use > *")].map(
        (line) => line.textContent,
      ),
    ).toEqual(["1.4 of 2 cores", "3.1 of 4 GB"]);
    const last = within(working).getAllByRole("cell")[4]!;
    expect(last.querySelector("time")).toHaveAttribute(
      "title",
      expect.stringMatching(/^Last activity .+ · Started .+$/),
    );
  });

  // The real-stack run's numbers (18 Nov 2026): a small use never rounds to nothing, and one core is one core.
  // Found in 18.1's first hour on a real stack: "member@example.invalid" ran under the State column, its pill drawn
  // over it (the table sized the column below the unbreakable address). As in People (WEB-U-117, WEB-U-382), the
  // address may break only after its @ or a dot, so the column is sized by its parts; your own row says "You".
  it("lets an owner's address break after its @ and dots, never inside a word", async () => {
    show(fake([listing()]));
    const table = await screen.findByRole("table", {
      name: "Running sandboxes",
    });
    const working = within(table).getAllByRole("row")[1]!;
    const owner = within(working).getAllByRole("cell")[0]!;
    expect(owner.querySelector(".cell-whole")!.innerHTML).toBe(
      "ben@<wbr>example.<wbr>org",
    );
    expect(owner).toHaveTextContent("ben@example.org");
  });

  it("says a small use in megabytes, and one core as one core", async () => {
    const MIB = 2 ** 20;
    const small = row({
      conversation_id: "0195d8c0-0000-7000-8000-00000000c00a",
      size: { cpu_millicores: 1000, memory_bytes: 512 * MIB, pids: 512 },
      usage: { cpu_millicores: 0, memory_bytes: 8.7 * MIB, pids: 3 },
    });
    show(
      fake([
        listing({
          items: [small],
          totals: {
            ...listing().totals,
            in_use: 1,
            working: 0,
            starting: 0,
            idle: 1,
            desktops: 0,
            reserved: { cpu_millicores: 3000, memory_bytes: 1.5 * GIB },
            usage: {
              cpu_millicores: 0,
              memory_bytes: 15.2 * MIB,
              measured_at: "2026-11-17T01:26:05Z",
            },
          },
        }),
      ]),
    );
    expect(
      await summaryLine(
        "1 of 6 running · 0 of 3 cores · 15.2 MB of 1.5 GB set aside",
      ),
    ).toBeVisible();
    const table = screen.getByRole("table", { name: "Running sandboxes" });
    expect(table).toHaveTextContent("0 of 1 core");
    expect(table).not.toHaveTextContent("1 cores");
    expect(table).toHaveTextContent("8.7 MB of 512 MB");
  });

  // Like every Settings page (reviewed on 18 Nov 2026): the page's name is its heading, then one muted summary line
  // and how sandboxes run, muted; no number larger than the page's name.
  it("shows one muted summary line under the page's name, and every row in order with its resources", async () => {
    show(fake([listing()]));
    const summary = await summaryLine(
      "4 of 6 running · Desktops 1 of 2 · 1.8 of 8 cores · 3.9 of 16 GB set aside",
    );
    expect(summary).toBeVisible();
    expect(summary).toHaveClass("type-small", "muted");
    expect(document.querySelector(".type-display")).toBeNull();
    expect(screen.getByText("Sandboxes run as Docker containers.")).toHaveClass(
      "muted",
    );
    expect(screen.queryByText(/waiting for a sandbox/)).toBeNull();
    const rows = within(
      screen.getByRole("table", { name: "Running sandboxes" }),
    ).getAllByRole("row");
    // The header, then the rows as the gateway ordered them.
    expect(rows).toHaveLength(5);
    expect(rows[1]).toHaveTextContent("ben@example.org");
    expect(rows[1]).toHaveTextContent("Working");
    expect(rows[1]).toHaveTextContent("1.4 of 2 cores");
    expect(rows[1]).toHaveTextContent("3.1 of 4 GB");
    expect(rows[2]).toHaveTextContent("Starting");
    // Starting: nothing to measure yet, so only what's set aside (the 140 review).
    expect(rows[2]).not.toHaveTextContent("Use not measured");
    expect(rows[2]).toHaveTextContent("2 cores4 GB set aside");
    expect(rows[3]).toHaveTextContent("Idle");
    expect(rows[3]).toHaveTextContent("Stops in about 4 min");
    expect(rows[4]).toHaveTextContent("You");
    expect(rows[4]).toHaveTextContent("Kept on");
    expect(rows[4]).toHaveTextContent("Desktop");
    expect(screen.queryByRole("region", { name: "Left behind" })).toBeNull();
  });

  // WEB-U-775 (decided on 25 Dec 2026): a watcher runs until it is stopped, so its sandbox has no hour at which it ends.
  it("says that a watching sandbox runs until its watcher is stopped, kept on or not, and still offers Stop now", async () => {
    const data = listing();
    const watching = { ...IDLE, watching: true, stops_at: null };
    const both = { ...KEPT, watching: true, stops_at: null };
    show(fake([{ ...data, items: [watching, both] }]));
    const rows = within(
      await screen.findByRole("table", { name: "Running sandboxes" }),
    ).getAllByRole("row");
    for (const at of [1, 2]) {
      expect(rows[at]).toHaveTextContent("Idle");
      expect(rows[at]).toHaveTextContent("Runs while it watches");
      expect(rows[at]).not.toHaveTextContent(/Stops in|Kept on/);
    }
    fireEvent.click(
      screen.getByRole("button", { name: /^More actions.*ben@example\.org/ }),
    );
    expect(
      screen.getByRole("menuitem", {
        name: "Stop ben@example.org's sandbox now",
      }),
    ).not.toHaveAttribute("aria-disabled", "true");
  });

  it("says the install is full, and how many wait", async () => {
    const data = listing();
    show(
      fake([
        {
          ...data,
          limits: { ...data.limits, slots: 4 },
          totals: { ...data.totals, waiting: 2 },
        },
      ]),
    );
    const summary = await summaryLine(
      "4 of 4 running · full · Desktops 1 of 2 · 1.8 of 8 cores · 3.9 of 16 GB set aside",
    );
    expect(summary).toBeVisible();
    expect(summary).toHaveAttribute("data-tone", "warn");
    expect(
      screen.getByText("2 tasks are waiting for a sandbox."),
    ).toBeVisible();
  });

  it("leaves Desktops out without a Desktop environment, and says Measuring… before the first sample", async () => {
    const data = listing({ items: [{ ...IDLE, usage: null }] });
    show(fake([{ ...data, totals: { ...data.totals, usage: null } }]));
    expect(
      await summaryLine("1 of 6 running · 8 cores · 16 GB set aside"),
    ).toBeVisible();
    expect(screen.queryByText(/Desktops/)).toBeNull();
    // Once on the row, its set-aside line under it (the 140 review: never a word twice).
    expect(screen.getAllByText("Measuring…")).toHaveLength(1);
    expect(screen.getByText("2 cores · 4 GB")).toBeVisible();
  });

  it("names the microVM backend's memory for what it is", async () => {
    const vm = (item: SandboxRow) => ({
      ...item,
      backend: "firecracker" as const,
    });
    show(
      fake([
        listing({
          backend: "firecracker",
          items: [WORKING, STARTING, IDLE, KEPT].map(vm),
        }),
      ]),
    );
    expect(
      await screen.findByText(
        "Sandboxes run as microVMs. A microVM's memory is what it takes on this computer, up to its size.",
      ),
    ).toBeVisible();
    // One kind only: no row repeats it.
    expect(screen.queryByText(/ · microVM$/)).toBeNull();
  });

  // Both backends side by side (ADR-0006's amendment of 29 Nov 2026; WEB-U-556): said once, and on each row.
  it("says when both kinds run, and which each row is (WEB-U-556)", async () => {
    show(
      fake([
        listing({
          items: [WORKING, { ...IDLE, backend: "firecracker" }],
        }),
      ]),
    );
    expect(
      await screen.findByText(
        "Sandboxes run as Docker containers and as microVMs; each row says which. A microVM's memory is what it takes on this computer, up to its size.",
      ),
    ).toBeVisible();
    // The kind follows the environment's name on one line.
    expect(screen.getByText("Minimal · microVM")).toBeVisible();
    expect(screen.getByText("Minimal · Docker container")).toBeVisible();
  });

  it("shows the empty state with no action", async () => {
    const data = listing({ items: [] });
    show(fake([{ ...data, totals: { ...data.totals, usage: null } }]));
    expect(
      await screen.findByText(
        "No sandbox is running. One starts when someone sends a message.",
      ),
    ).toBeVisible();
    expect(screen.queryByRole("table")).toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("says plainly when the sandboxes can't be read, and tries again", async () => {
    const api = fake(new Error("down"));
    show(api);
    expect(
      await screen.findByText("Couldn't read the sandboxes."),
    ).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(api.sandboxes).toHaveBeenCalledTimes(2);
  });

  it("lists what was left behind above the table, with a copyable remove command", async () => {
    const writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    show(
      fake([
        listing({
          left_behind: [
            {
              kind: "network",
              name: "tqa-sbx-18e7c62210a67d70",
              age_seconds: 660,
              reason: "sandbox_failed",
              remove: "docker network rm tqa-sbx-18e7c62210a67d70",
            },
          ],
        }),
      ]),
    );
    const section = await screen.findByRole("region", { name: "Left behind" });
    expect(section).toHaveTextContent(
      "A network tqa-sbx-18e7c62210a67d70, 11 minutes old: the engine wouldn't remove it",
    );
    expect(
      within(section).getByText("docker network rm tqa-sbx-18e7c62210a67d70"),
    ).toBeVisible();
    fireEvent.click(within(section).getByRole("button", { name: "Copy" }));
    expect(writeText).toHaveBeenCalledWith(
      "docker network rm tqa-sbx-18e7c62210a67d70",
    );
    expect(
      await within(section).findByRole("button", { name: "Copied" }),
    ).toBeVisible();
    // Above the table, in reading order.
    const table = screen.getByRole("table", { name: "Running sandboxes" });
    expect(
      section.compareDocumentPosition(table) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    vi.unstubAllGlobals();
  });

  it("shows 200 of 201 and reads the next page on Show more", async () => {
    const many = Array.from({ length: 200 }, (_, index) =>
      row({
        conversation_id: `0195d8c0-0000-7000-8000-${String(index).padStart(12, "0")}`,
      }),
    );
    const first = listing({
      items: many,
      next_after: many[199]?.conversation_id ?? null,
    });
    const second = listing({ items: [IDLE] });
    const api = fake([first, second]);
    show(api);
    expect(await screen.findByText("Showing 200 of 200")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    expect(
      await screen.findByText("ben@example.org", {
        exact: false,
        selector: "tr:nth-child(201) *",
      }),
    ).toBeVisible();
    expect(api.sandboxes).toHaveBeenLastCalledWith(many[199]?.conversation_id);
    expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
  });

  it("is for administrators only", () => {
    show(fake([listing()]), member);
    expect(
      screen.getByText("Only administrators can see the sandboxes."),
    ).toBeVisible();
    expect(screen.queryByRole("table")).toBeNull();
  });
});

describe("WEB-U-487 Stop now: the menu, the confirm and every result's words", () => {
  // ben@ owns the working and the idle sandbox: `which` is the row among his, in the listing's order.
  async function openStop(name: string, which = 0) {
    const menus = await screen.findAllByRole("button", {
      name: `More actions for ${name}'s sandbox`,
    });
    fireEvent.click(menus[which] as HTMLElement);
    return screen.getByRole("menuitem", { name: `Stop ${name}'s sandbox now` });
  }

  it("is enabled on an idle row and dimmed with its reason on a working one", async () => {
    show(fake([listing()]));
    const working = await openStop("ben@example.org");
    expect(working).toHaveAttribute("aria-disabled", "true");
    expect(working).toHaveAccessibleDescription(
      "It is working now; it can be stopped once the run ends.",
    );
  });

  it("asks once, naming the owner, and the kept-on and kept sign-in lines only where due", async () => {
    const stop = vi.fn<SandboxesApi["stop"]>(() => Promise.resolve());
    const api = fake(
      [listing(), listing({ items: [WORKING, STARTING, KEPT] })],
      stop,
    );
    show(api);
    fireEvent.click(await openStop("ben@example.org", 1));
    const dialog = await screen.findByRole("dialog", {
      name: "Stop ben@example.org's sandbox?",
    });
    expect(dialog).toHaveTextContent(
      "The task keeps its files and history. Its next message starts a new sandbox, and its owner sees a note in the task.",
    );
    expect(dialog).not.toHaveTextContent("kept on");
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Stop sandbox" }),
    );
    // The mutation starts on the next tick.
    await waitFor(() =>
      expect(stop).toHaveBeenCalledWith(
        IDLE.conversation_id,
        expect.any(String),
      ),
    );
    expect(
      await screen.findByText("Stopping ben@example.org's sandbox."),
    ).toBeVisible();
    expect(screen.queryByRole("dialog")).toBeNull();
    // The list is read again; the stopped row is gone.
    expect(api.sandboxes).toHaveBeenCalledTimes(2);
  });

  // WEB-U-935 (18.7.1): a Stop ended the watchers without a word. They come back, and the question says so first.
  it.each([
    [1, "Its agent is told, and starts its watcher again in a new sandbox."],
    [2, "Its agent is told, and starts its 2 watchers again in a new sandbox."],
  ])("says that its %i watchers start again", async (watchers, said) => {
    const watching = { ...IDLE, watching: true, watchers, stops_at: null };
    show(fake([listing({ items: [WORKING, watching] })]));
    fireEvent.click(await openStop("ben@example.org", 1));
    const dialog = await screen.findByRole("dialog", {
      name: "Stop ben@example.org's sandbox?",
    });
    expect(dialog).toHaveTextContent(
      `The task keeps its files and history, and its owner sees a note in the task. ${said}`,
    );
    expect(dialog).not.toHaveTextContent("Its next message");
  });

  it("warns on a kept-on Desktop, your own named as yours", async () => {
    show(fake([listing()]));
    fireEvent.click(await openStop("admin@example.invalid"));
    const dialog = await screen.findByRole("dialog", {
      name: "Stop your sandbox?",
    });
    expect(dialog).toHaveTextContent(
      "It is kept on: its owner chose to keep it running.",
    );
    expect(dialog).toHaveTextContent("Its desktop sign-in ends with it.");
  });

  it.each([
    [
      "working",
      "ben@example.org's sandbox is working now; it can't be stopped until the run ends.",
    ],
    [
      "work_waiting",
      "A message is waiting for ben@example.org's sandbox; it can't be stopped until that run ends.",
    ],
    ["not_found", "That sandbox has already stopped."],
  ])("says what a %s refusal means", async (code, sentence) => {
    const stop = vi.fn<SandboxesApi["stop"]>(() =>
      Promise.reject(
        new ApiError(code === "not_found" ? 404 : 409, code, "refused"),
      ),
    );
    show(fake([listing()], stop));
    fireEvent.click(await openStop("ben@example.org", 1));
    const dialog = await screen.findByRole("dialog", {
      name: "Stop ben@example.org's sandbox?",
    });
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Stop sandbox" }),
    );
    expect(await within(dialog).findByText(sentence)).toBeVisible();
  });

  // After a refusal the row has changed (reviewed on 18 Nov 2026): the dialog says why as its own notice, offers only
  // Close, and the list is read again so the row shows what it is now.
  it.each(["working", "work_waiting", "not_found"])(
    "offers only Close after a %s refusal, and reads the list again",
    async (code) => {
      const stop = vi.fn<SandboxesApi["stop"]>(() =>
        Promise.reject(
          new ApiError(code === "not_found" ? 404 : 409, code, "refused"),
        ),
      );
      const now = listing({
        items: listing().items.map((item) =>
          item.conversation_id === IDLE.conversation_id
            ? {
                ...item,
                state: "working",
                can_stop: false,
                stop_refusal: "working",
              }
            : item,
        ),
      });
      const api = fake([listing(), now], stop);
      show(api);
      fireEvent.click(await openStop("ben@example.org", 1));
      const dialog = await screen.findByRole("dialog", {
        name: "Stop ben@example.org's sandbox?",
      });
      fireEvent.click(
        within(dialog).getByRole("button", { name: "Stop sandbox" }),
      );
      const notice = await within(dialog).findByRole("alert");
      expect(notice).toHaveClass("confirm-notice");
      expect(notice).not.toHaveClass("error-message");
      expect(
        within(dialog).queryByRole("button", { name: "Stop sandbox" }),
      ).toBeNull();
      expect(
        within(dialog).queryByRole("button", { name: "Cancel" }),
      ).toBeNull();
      expect(
        within(dialog).getByRole("button", { name: "Close" }),
      ).toBeEnabled();
      await waitFor(() => expect(api.sandboxes).toHaveBeenCalledTimes(2));
      await waitFor(() =>
        expect(
          within(
            screen.getByRole("table", { name: "Running sandboxes" }),
          ).getAllByRole("row")[3],
        ).toHaveTextContent("Working"),
      );
    },
  );

  it("shows a failed request's own words", async () => {
    const stop = vi.fn<SandboxesApi["stop"]>(() =>
      Promise.reject(new Error("The request failed.")),
    );
    show(fake([listing()], stop));
    fireEvent.click(await openStop("ben@example.org", 1));
    const dialog = await screen.findByRole("dialog", {
      name: "Stop ben@example.org's sandbox?",
    });
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Stop sandbox" }),
    );
    expect(
      await within(dialog).findByText("The request failed."),
    ).toBeVisible();
  });
});

describe("WEB-U-488 the page never renders a task's title, link or count", () => {
  it("shows the owner's email and the environment, and no planted string nor any link on a row", async () => {
    const planted = "Quarterly figures for ACME-7731";
    const data = listing();
    // A gateway that leaked a title would be refused by the validator; here the page itself is the subject: it
    // reads only the documented fields, so extra ones never reach the screen.
    const leaky = {
      ...data,
      items: data.items.map((item) => ({ ...item, title: planted })),
    } as SandboxListing;
    show(fake([leaky]));
    const table = await screen.findByRole("table", {
      name: "Running sandboxes",
    });
    expect(table).not.toHaveTextContent(planted);
    expect(table).not.toHaveTextContent("ACME-7731");
    expect(within(table).queryByRole("link")).toBeNull();
    expect(table).toHaveTextContent("ben@example.org");
    expect(table).toHaveTextContent("Minimal");
    // The administrator's own row reads "You" and nothing more than the others.
    const own = within(table).getAllByRole("row").at(-1);
    expect(own).toHaveTextContent("You");
    expect(own).not.toHaveTextContent(admin.email);
  });
});

// WEB-U-543 (18.2.2): a Desktop a person holds through Take over says so, where it said "It is working now" (the
// owner's real use, 24 Nov 2026: nothing was running; a person had the screen).
describe("WEB-U-543 a Desktop a person holds says so", () => {
  const HELD = row({
    conversation_id: "0195d8c0-0000-7000-8000-00000000c005",
    environment: { name: "desktop", display_name: "Desktop", desktop: true },
    can_stop: false,
    stop_refusal: "working",
    screen_held: true,
  });

  it("dims Stop now with the person's hold as its reason", async () => {
    show(fake([listing({ items: [HELD] })]));
    fireEvent.click(
      await screen.findByRole("button", {
        name: "More actions for ben@example.org's sandbox",
      }),
    );
    const stop = screen.getByRole("menuitem", {
      name: "Stop ben@example.org's sandbox now",
    });
    expect(stop).toHaveAttribute("aria-disabled", "true");
    expect(stop).toHaveAccessibleDescription(
      "A person is using this desktop through Take over; it can be stopped once it is handed back.",
    );
  });

  it("words a refused stop by the hold when the row was held, and by the run otherwise", () => {
    const refused = new ApiError(409, "working", "conflict");
    expect(stopRefusal(refused, "ben@example.org", t, true)).toBe(
      "ben@example.org's desktop is in use through Take over; it can be stopped once it is handed back.",
    );
    expect(stopRefusal(refused, "ben@example.org", t, false)).toBe(
      "ben@example.org's sandbox is working now; it can't be stopped until the run ends.",
    );
  });
});
