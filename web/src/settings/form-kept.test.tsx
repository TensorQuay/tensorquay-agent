import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import { ApiError } from "../api/error";
import { fakeAdmin, secretItem } from "../test/admin";
import { fakeAdminHostKeys, fakeHostKeys, hostKey } from "../test/host-keys";
import { fakeLimits, limit, TEAM_LIMITS } from "../test/limits";
import { ADMIN } from "../test/models-app";
import { fakeProfiles, profile } from "../test/profiles";
import { readAgain } from "../test/read-again";
import { fakeRoutes, route } from "../test/routes";
import { fakeTemplates, LISTED } from "../test/templates-admin";

import { EnvironmentsSettings } from "./EnvironmentsSettings";
import { HostKeyPage } from "./host-keys/HostKeyPage";
import { SharedKeyPage } from "./host-keys/SharedKeys";
import { LimitsSettings } from "./LimitsSettings";
import { ModelsSettings } from "./ModelsSettings";
import { ProfilesSettings, type ChoicesApi } from "./ProfilesSettings";
import { SecretsSettings } from "./SecretsSettings";
import { SettingsShell } from "./SettingsShell";

vi.mock("next/navigation", () => ({
  usePathname: () => "/settings/tokens",
  useRouter: () => ({ push: () => undefined }),
}));

const unreachable = () =>
  Promise.reject(new ApiError(502, "invalid_response", "x"));
function show(page: ReactNode) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  render(<QueryClientProvider client={cache}>{page}</QueryClientProvider>);
  return cache;
}
const press = (name: string) =>
  fireEvent.click(screen.getByRole("button", { name }));
/** Opens a row's "…" menu and chooses one of its items. */
function fromMenu(row: string, item: string) {
  press(`More actions for ${row}`);
  fireEvent.click(screen.getByRole("menuitem", { name: item }));
}

afterEach(() => {
  vi.restoreAllMocks();
});

const teamLimits = () =>
  fakeLimits({
    limits: [
      limit("admission.slots", { value: 4, default: 4 }),
      limit("admission.per_user", { value: 4, default: 4 }),
      ...TEAM_LIMITS,
    ],
  }).api;
const limits = teamLimits();
const secrets = fakeAdmin({ secrets: [secretItem("spare")] }).api;
const routes = fakeRoutes({
  routes: [route("local", { display_name: "Local" })],
}).api;
const environments = fakeTemplates({ environments: LISTED }).api;
const profiles = fakeProfiles({
  profiles: [profile("review", { display_name: "Code review" })],
}).api;
const none = () => Promise.resolve({ items: [] });
const choices: ChoicesApi = {
  models: none,
  templates: none,
  connectors: none,
};

// Found on 16 Dec 2026: a settings list reads itself again as its reader comes back to the window, and when that failed,
// as while the gateway restarts behind a proxy, the page gave way to "could not be loaded" with the open dialog and what
// was typed in it. WEB-E2E-185 does the same on every form, in a browser.
describe("WEB-U-624 a settings dialog stays when the list behind it can't be read", () => {
  it.each([
    [
      "a limit",
      <LimitsSettings key="1" me={ADMIN} api={limits} />,
      () => vi.spyOn(limits, "limits"),
      () => press("Edit Tasks running at once"),
    ],
    [
      "a helpers' setting",
      <LimitsSettings key="2" me={ADMIN} api={limits} />,
      () => vi.spyOn(limits, "limits"),
      () => press("Edit Check before a team finishes"),
    ],
    ...["Change who may use", "Set the reminder for", "Delete"].map(
      (item) =>
        [
          `a shared key: ${item}`,
          <SecretsSettings key={item} me={ADMIN} api={secrets} />,
          () => vi.spyOn(secrets, "secrets"),
          () => fromMenu("shared key spare", `${item} shared key spare`),
        ] as const,
    ),
    [
      "a shared key's new value",
      <SecretsSettings key="replace" me={ADMIN} api={secrets} />,
      () => vi.spyOn(secrets, "secrets"),
      () => press("Replace shared key spare"),
    ],
    [
      "a model's check",
      <ModelsSettings key="3" me={ADMIN} api={routes} />,
      () => vi.spyOn(routes, "routes"),
      () => fromMenu("route Local", "Check route Local"),
    ],
    ...(
      [
        ["Delete", "Delete environment Minimal"],
        ["Make default", "Make Minimal the default"],
      ] as const
    ).map(
      ([item, name]) =>
        [
          `an environment: ${item}`,
          <EnvironmentsSettings key={item} me={ADMIN} api={environments} />,
          () => vi.spyOn(environments, "environments"),
          () => fromMenu("environment Minimal", name),
        ] as const,
    ),
    [
      "an agent profile: Delete",
      <ProfilesSettings
        key="profiles"
        me={ADMIN}
        api={profiles}
        choices={choices}
      />,
      () => vi.spyOn(profiles, "profiles"),
      () =>
        fromMenu(
          "agent profile Code review",
          "Delete agent profile Code review",
        ),
    ],
    [
      "an agent profile: Delete, while what profiles choose from can't be read",
      <ProfilesSettings
        key="choices"
        me={ADMIN}
        api={profiles}
        choices={choices}
      />,
      () => vi.spyOn(choices, "models"),
      () =>
        fromMenu(
          "agent profile Code review",
          "Delete agent profile Code review",
        ),
    ],
  ] as const)("%s", async (_name, page, read, open) => {
    const cache = show(page);
    await screen.findAllByRole("table");
    await vi.waitFor(() => {
      open();
    });
    const dialog = screen.getByRole("dialog");
    const failing = read().mockImplementation(unreachable);
    await readAgain(cache);
    expect(failing).toHaveBeenCalled();
    expect(screen.getByRole("dialog")).toBe(dialog);
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    // Once nothing is open, the page says that its list could not be read, and reads it again when asked.
    fireEvent.click(
      within(dialog).getAllByRole("button", { name: /^(Cancel|Close)/ })[0] ??
        dialog,
    );
    const again = await screen.findByRole("button", { name: "Try again" });
    expect(screen.queryByRole("table")).toBeNull();
    failing.mockRestore();
    fireEvent.click(again);
    expect((await screen.findAllByRole("table")).length).toBeGreaterThan(0);
  });

  // In an outage the dialog's own read fails as well as the list's.
  it("keeps who may use a shared key, with Save", async () => {
    const { api: server, consumerWrites } = fakeAdmin({
      secrets: [secretItem("spare")],
      choices: [{ kind: "route", name: "local" }],
    });
    const cache = show(<SecretsSettings me={ADMIN} api={server} />);
    await screen.findByRole("table");
    fromMenu("shared key spare", "Change who may use shared key spare");
    const box = await screen.findByRole("checkbox", { name: "local" });
    fireEvent.click(box);
    const outage = [
      vi.spyOn(server, "secrets").mockImplementation(unreachable),
      vi.spyOn(server, "consumerChoices").mockImplementation(unreachable),
    ];
    await readAgain(cache);
    expect(screen.getByRole("checkbox", { name: "local" })).toBe(box);
    expect(box).toBeChecked();
    for (const read of outage) {
      expect(read).toHaveBeenCalled();
      read.mockRestore();
    }
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(
      await screen.findByText("Saved who may use shared key spare."),
    ).toBeVisible();
    expect(consumerWrites).toEqual([
      {
        name: "spare",
        consumers: [{ kind: "route", name: "local" }],
        version: 1,
      },
    ]);
  });

  it("keeps a key's own page, a person's and a shared one's", async () => {
    const own = fakeHostKeys({ keys: [hostKey({ id: "one" })] }).api;
    const shared = fakeAdminHostKeys({
      items: [hostKey({ id: "two", shared: true, users: "all" })],
    }).api;
    for (const [page, outage] of [
      [<HostKeyPage key="own" id="one" api={own} />, [vi.spyOn(own, "keys")]],
      [
        <SharedKeyPage key="shared" id="two" api={shared} />,
        [vi.spyOn(shared, "keys"), vi.spyOn(shared, "people")],
      ],
    ] as const) {
      const cache = show(page);
      const name = await screen.findByLabelText("Name");
      fireEvent.change(name, { target: { value: "HALF_TYPED" } });
      for (const read of outage) {
        read.mockClear();
        read.mockImplementation(unreachable);
      }
      await readAgain(cache);
      for (const read of outage) expect(read).toHaveBeenCalled();
      expect(screen.getByLabelText("Name")).toBe(name);
      expect(name).toHaveValue("HALF_TYPED");
      cleanup();
    }
  });

  it("keeps the section when a later check of the sign-in fails", async () => {
    const me = vi.spyOn(api, "me").mockResolvedValueOnce(ADMIN);
    const cache = show(
      <SettingsShell section="tokens">
        {(user) => <input aria-label={`A form of ${user.email}`} />}
      </SettingsShell>,
    );
    const field = await screen.findByLabelText(`A form of ${ADMIN.email}`);
    fireEvent.change(field, { target: { value: "half-typed" } });
    me.mockImplementation(unreachable);
    await readAgain(cache, ["session"]);
    expect(cache.getQueryState(["session"])?.status).toBe("error");
    expect(screen.getByLabelText(`A form of ${ADMIN.email}`)).toBe(field);
    expect(field).toHaveValue("half-typed");
    me.mockRestore();
  });
});

// Found in review on 16 Dec 2026: the list's failure outlives the outage until it is read again, so the save that closed
// the form brought it up: "could not be loaded", in the place of what was saved.
const FAILED = "The limits could not be loaded.";
describe("WEB-U-624 what is saved after an outage", () => {
  const save = () =>
    fireEvent.click(
      within(screen.getByRole("dialog")).getByRole("button", { name: /^Save/ }),
    );
  it.each([
    [
      "a limit",
      "Edit Tasks running at once",
      "Value (tasks)",
      "3",
      "Saved Tasks running at once: 3 tasks.",
    ],
    [
      "a helpers' setting",
      "Edit Check before a team finishes",
      "Command",
      "npm test",
      "Saved Check before a team finishes: npm test.",
    ],
  ])(
    "is said at once, over the list: %s",
    async (_name, edit, field, value, said) => {
      const server = teamLimits();
      const list = server.limits.bind(server);
      const team = server.agentTeams.bind(server);
      const cache = show(<LimitsSettings me={ADMIN} api={server} />);
      await vi.waitFor(() => {
        press(edit);
      });
      fireEvent.change(screen.getByLabelText(field), { target: { value } });
      server.limits = unreachable;
      server.agentTeams = unreachable;
      await readAgain(cache);
      // The server is back, and its line is slow.
      const { promise: slow, resolve: arrives } = Promise.withResolvers<null>();
      server.limits = async () => {
        await slow;
        return list();
      };
      server.agentTeams = async () => {
        await slow;
        return team();
      };
      save();
      expect(await screen.findByText(said)).toBeVisible();
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(screen.queryByText(FAILED)).toBeNull();
      // The helpers' two settings have a read of their own, which saving one of them asks for again.
      if (field === "Command")
        expect(
          screen.queryByText(
            "The helpers' model and check could not be loaded.",
          ),
        ).toBeNull();
      arrives(null);
      await readAgain(cache);
      expect(screen.getByText(said)).toBeVisible();
      expect(screen.queryByText(FAILED)).toBeNull();
      const [, now = ""] = /: (.*)\.$/.exec(said) ?? [];
      expect(
        screen.getByRole("cell", { name: (name) => name.startsWith(now) }),
      ).toBeVisible();
    },
  );

  it("gives way to the failure when the list can't be read after all", async () => {
    const server = teamLimits();
    const list = server.limits.bind(server);
    const cache = show(<LimitsSettings me={ADMIN} api={server} />);
    await vi.waitFor(() => {
      press("Edit Tasks running at once");
    });
    fireEvent.change(screen.getByLabelText("Value (tasks)"), {
      target: { value: "3" },
    });
    server.limits = unreachable;
    await readAgain(cache);
    save();
    const again = await screen.findByRole("button", { name: "Try again" });
    // WEB-U-276: a retry that fails again leaves the focus on the button, one that works takes it to the list.
    again.focus();
    const { promise: slow, reject: fails } = Promise.withResolvers<never>();
    server.limits = () => slow;
    fireEvent.click(again);
    await act(() => new Promise((resolve) => setTimeout(resolve, 20)));
    expect(screen.getByRole("button", { name: "Try again" })).toBe(again);
    server.limits = unreachable;
    fails(new ApiError(502, "invalid_response", "x"));
    await readAgain(cache);
    expect(screen.getByRole("button", { name: "Try again" })).toBe(again);
    expect(again).toHaveFocus();
    server.limits = list;
    fireEvent.click(again);
    await screen.findAllByRole("table");
    await vi.waitFor(() => {
      expect(document.body).not.toHaveFocus();
    });
  });
});
