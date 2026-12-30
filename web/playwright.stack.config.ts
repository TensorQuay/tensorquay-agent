import { dirname, join } from "node:path";

import { defineConfig } from "@playwright/test";

import { budget } from "./e2e/stack-start";

/** The browser a stack suite runs in: Chromium by default, WebKit for Safari, Firefox (the driver refuses anything else). */
function stackBrowser() {
  const browser = process.env.TQA_STACK_BROWSER ?? "chromium";
  if (browser !== "chromium" && browser !== "firefox" && browser !== "webkit")
    throw new Error("TQA_STACK_BROWSER must be chromium, firefox or webkit");
  return browser;
}

/**
 * The suites that measure the page itself: its worst stall, its samples of each frame, its delays. A trace's snapshots
 * and pictures are taken inside the page, and every `page.evaluate` would first wait for a snapshot of each frame, a
 * preview kept busy for 8 s included, so these suites' traces go without. (Playwright then keeps no requests either.)
 */
const MEASURED = ["desktop", "previews", "ux"];
const measured = MEASURED.includes(process.env.TQA_STACK_SUITE ?? "");

/** Each suite of the drivers and its files; a suite that isn't here fails, instead of passing with another one's test. */
const SUITES: Record<string, string | string[]> = {
  accounts: "accounts-stack.spec.ts",
  admin: "admin-stack.spec.ts",
  // One worker runs files in name order: the edge cases (026..030), an ended team (WEB-E2E-062), a team in two rounds (E2E-AGENTS-040), then 021..025, and 020 last.
  agents: [
    "agents-edges-stack.spec.ts",
    "agents-ended-stack.spec.ts",
    "agents-files-stack.spec.ts",
    "agents-helpers-stack.spec.ts",
    "agents-lead-unread-stack.spec.ts",
    "agents-rounds-stack.spec.ts",
    "agents-stack.spec.ts",
  ],
  // WEB-E2E-321…327: files attached, seen, heard, refused, downloaded, previewed over a restart, printed.
  attachments: "attachments-stack.spec.ts",
  // WEB-E2E-004.
  // WEB-E2E-286 and 287: an open page over a sleeping microVM, each situation watched for 65 s.
  asleep: "asleep-stack.spec.ts",
  basic: "full-stack.spec.ts",
  // WEB-E2E-392: Docker and microVMs beside each other.
  "both-engines": "both-engines-stack.spec.ts",
  "catch-up": "catch-up-stack.spec.ts",
  "channel-members": "channel-members-stack.spec.ts",
  channels: "channel-stack.spec.ts",
  connector: "connector-stack.spec.ts",
  // WEB-E2E-330…335: a connector while tasks use it (web_connector_life.py).
  "connector-life": "connector-life-stack.spec.ts",
  // WEB-E2E-071..077: the Desktop environment on the desktop suite's stack; WEB-E2E-283 and 284 on the same.
  desktop: [
    "desktop-stack.spec.ts",
    "desktop-save-stack.spec.ts",
    "desktop-show-stack.spec.ts",
  ],
  egress: "egress-stack.spec.ts",
  // E2E-ENV-010 and E2E-ENV-012, and E2E-PROFILE-018 on the same scripted model.
  environment: ["environment-stack.spec.ts", "profile-tools-stack.spec.ts"],
  // WEB-E2E-293…301: everyday life with a task, and what goes wrong then.
  everyday: ["everyday-stack.spec.ts", "everyday-trouble-stack.spec.ts"],
  // The suite's own, then the c15 feature matrix's gap in the Files panel.
  files: [
    "files-stack.spec.ts",
    "files-c15-stack.spec.ts",
    "shown-files-stack.spec.ts",
    "many-files-stack.spec.ts",
    "picture-worker-stack.spec.ts",
  ],
  // WEB-E2E-386…390: going back and Try again, with a provider that refuses for a word in the request, or is away.
  "going-back": "going-back-stack.spec.ts",
  // WEB-E2E-365…368: a task by touch alone, by keyboard alone, and a page that waits.
  hands: "hands-stack.spec.ts",
  // WEB-E2E-035, run by crates/tqa-sandbox/tests/egress/web_host_keys.py on the host-keys stack.
  "host-keys": "host-keys-stack.spec.ts",
  "key-use": "key-use-stack.spec.ts",
  "key-use-connector": "key-use-connector-stack.spec.ts",
  "key-use-push": "key-use-push-stack.spec.ts",
  "models-people": "models-people-stack.spec.ts",
  // WEB-E2E-163, on a stack of its own: with the accounts suite's, its sign-ins could pass the limit.
  "password-reset": "password-reset-stack.spec.ts",
  // WEB-E2E-126: read_file on PDFs, on a route with vision and one without.
  pdf: "pdf-stack.spec.ts",
  // WEB-E2E-303…309: two people on one installation.
  people: "people-stack.spec.ts",
  // WEB-E2E-032 and the real sites of 18.0 (WEB-E2E-122) on one stack.
  previews: ["previews-site-stack.spec.ts", "previews-stack.spec.ts"],
  // WEB-E2E-378, run by crates/tqa-sandbox/tests/egress/web_refused_stays.py.
  "refused-stays": "refused-stays-stack.spec.ts",
  profile: "profile-stack.spec.ts",
  // WEB-E2E-340…342: a model with bad moments, and one that is changed, over each protocol.
  protocols: "protocols-stack.spec.ts",
  // WEB-E2E-018, T22's Keep environment on with the same one slot (the c15 stack gaps), WEB-E2E-155's Send now, and
  // WEB-E2E-377's message sent again after its Cancel.
  queue: [
    "queue-stack.spec.ts",
    "queue-keep-environment-stack.spec.ts",
    "send-now-stack.spec.ts",
    "sent-again-stack.spec.ts",
  ],
  "reply-cut": ["reply-cut-stack.spec.ts", "thinking-level-stack.spec.ts"],
  screen: "screen-stack.spec.ts",
  // Settings: its pages, the c15 gaps (WEB-E2E-057…061), WEB-E2E-064, 067 and 068…070.
  settings: [
    "settings-c15-stack.spec.ts",
    "settings-engines-stack.spec.ts",
    "settings-models-checks-stack.spec.ts",
    "settings-stack.spec.ts",
    "settings-limits-desktop-stack.spec.ts",
    "settings-zh-spacing-stack.spec.ts",
    "settings-models-server-stack.spec.ts",
    "settings-engines-answer-stack.spec.ts",
  ],
  // WEB-E2E-310…313: what Status says while something is broken.
  status: "status-stack.spec.ts",
  // The task page's G6 cases, and the c15 stack gaps: WEB-E2E-050…055 and -042.
  "task-page": [
    "task-page-stack.spec.ts",
    "task-page-c15-stack.spec.ts",
    "task-page-recovery-stack.spec.ts",
    "task-page-repeat-stack.spec.ts",
    "task-page-retries-stack.spec.ts",
    "task-page-starts-stack.spec.ts",
  ],
  // WEB-E2E-316…320: a task stopped, moved, restarted, deleted and waiting.
  tasks: "tasks-stack.spec.ts",
  titles: "titles-stack.spec.ts",
  ux: "ux-invariants.spec.ts",
  "ux-review": "ux-review-stack.spec.ts",
  // WEB-E2E-336…339: watchers as a person meets them; 360…363: tasks that talk to each other.
  watching: ["talking-stack.spec.ts", "watching-stack.spec.ts"],
  workspaces: "workspaces-stack.spec.ts",
};
const suite = process.env.TQA_STACK_SUITE ?? "basic";
const files = SUITES[suite];
if (files === undefined)
  throw new Error(`TQA_STACK_SUITE names no suite: ${suite}`);

/** WEB-E2E-004 owns no page server; the driver supplies a real gateway stack. */
export default defineConfig({
  testDir: "./e2e",
  testMatch: files,
  forbidOnly: Boolean(process.env.CI),
  retries: 0,
  // Baselines are never rewritten by a check run; TQA_STACK_UPDATE_SNAPSHOTS=1 rewrites the ones a suite reads, for a
  // release that changes the screens they show (each new baseline is reviewed before it is committed).
  updateSnapshots:
    process.env.TQA_STACK_UPDATE_SNAPSHOTS === "1" ? "all" : "none",
  workers: 1,
  // A test without its own budget still has room for one start (e2e/stack-start.ts).
  timeout: budget(1, 60_000),
  expect: { timeout: 30_000 },
  // Every test.step in the log, so a run's log shows each part of a suite it reached (WEB-E2E-004, -021).
  reporter: [["list", { printSteps: true }]],
  outputDir: process.env.TQA_WEB_EVIDENCE_DIR
    ? join(process.env.TQA_WEB_EVIDENCE_DIR, "playwright")
    : process.env.TQA_STACK_RESULT
      ? join(dirname(process.env.TQA_STACK_RESULT), "playwright")
      : "test-results/stack",
  snapshotPathTemplate: process.env.TQA_UX_BASELINES
    ? `${process.env.TQA_UX_BASELINES}/{arg}{ext}`
    : "{testDir}/__screenshots__/{platform}/{arg}{ext}",
  use: {
    baseURL: process.env.TQA_STACK_URL,
    viewport: { width: 1440, height: 1000 },
    reducedMotion: "reduce",
    browserName: stackBrowser(),
    // A failed test keeps its trace in `outputDir`, which the workflow uploads with the suite's evidence: two failures
    // on main (17 Dec 2026) left nothing that said which step stood still or which request failed. It holds what the
    // driver made up for this one stack (its accounts, passwords and setup token), and the stack is gone by then.
    trace: {
      mode: "retain-on-failure",
      snapshots: !measured,
      screenshots: !measured,
    },
    // No click, fill or page load waits for ever: one that does fails by its own name and keeps its trace, before the
    // driver ends the whole run (10 minutes for most suites). The longest whole test so far
    // took 4.4 minutes, so no step that passes comes near it.
    actionTimeout: 300_000,
    navigationTimeout: 300_000,
    // Chrome on a desktop keeps a sandboxed frame off the page's thread (IsolateSandboxedIframes, site-per-process,
    // both on by default there); Playwright's headless shell leaves them off, so a preview page busy for 8 s stalled
    // the app's thread in the suite as it never does in Chrome (WEB-E2E-122, the finding of 12 Nov 2026). The suite
    // runs Chromium as Chrome runs; WebKit and Firefox take no Chromium flags.
    launchOptions:
      stackBrowser() === "chromium"
        ? {
            args: [
              "--enable-features=IsolateSandboxedIframes",
              "--site-per-process",
            ],
          }
        : {},
  },
});
