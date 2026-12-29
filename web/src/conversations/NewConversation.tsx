"use client";

import { Bot, FolderOpen, Info } from "lucide-react";
import Link from "next/link";
import { useCallback, useEffect, useId, useRef, useState } from "react";

import { ApiError } from "../api/error";
import { useSession } from "../auth/use-session";
import { useHeldAttachments } from "../files/use-held-attachments";
import { useT } from "../i18n/I18nProvider";
import type { Translate } from "../i18n/translate";
import { APP_NAME } from "../lib/app";
import { TabTitle } from "../shell/TabTitle";
import {
  actionFailure,
  failureSentence,
  NO_DESKTOP_HERE,
  requestFailureMessage,
} from "../transcript/action-failure";
import { Composer } from "../transcript/Composer";
import { OptimisticMessage } from "../transcript/OptimisticMessage";
import { Button } from "../ui/Button";
import { ErrorMessage } from "../ui/ErrorMessage";
import { Icon } from "../ui/Icon";
import { MenuButton } from "../ui/MenuButton";
import { RetryButton } from "../ui/RetryButton";
import { useCoarsePointer } from "../ui/use-coarse-pointer";
import { useUnsent } from "../unsent/use-unsent";
import { useWorkspaces } from "../workspaces/use-workspaces";
import { workspaceName } from "../workspaces/workspace-state";
import { WorkspacePicker } from "../workspaces/WorkspacePicker";

import { ChipRemove } from "./ChipRemove";
import { ConversationBar } from "./ConversationBar";
import { EnvironmentPicker } from "./EnvironmentPicker";
import { defaultRoute, modelLabels } from "./model-labels";
import { ModelPicker } from "./ModelPicker";
import { ThinkingPicker } from "./ThinkingPicker";
import { useNoTasksYet } from "./use-conversation-list";
import { goneProfile, useFirstMessage } from "./use-first-message";
import { useModels } from "./use-models";
import { useProfiles } from "./use-profiles";
import { useTemplates } from "./use-templates";
import "../i18n/deferred-catalogue";
import "./start-catalogue";

/**
 * Why no task was made of the first message. The refusals of a send, but for what was chosen here and went meanwhile:
 * the model; the workspace, which somebody shares no longer (a 403, WEB-U-845), never a task; the agent profile and the
 * environment, which the gateway answers otherwise once they are deleted than while they can't be used (WEB-U-865).
 */
function notMade(error: Error, t: Translate): string {
  if (error instanceof ApiError && goneProfile(error))
    return failureSentence(actionFailure("profile_unusable"), t);
  if (error instanceof ApiError && error.code === "unknown_template")
    return failureSentence(actionFailure("template_unavailable"), t);
  if (error instanceof ApiError && error.code === "desktop_needs_docker")
    return failureSentence(NO_DESKTOP_HERE, t);
  if (error instanceof ApiError && error.code === "model_gone")
    return t("controls.modelGone");
  if (error instanceof ApiError && error.code === "forbidden")
    return failureSentence(actionFailure("workspace_edit_required"), t);
  return requestFailureMessage(error, t);
}

/**
 * Reads models, environments and workspaces; its first send creates the conversation (on the chosen workspace, or a
 * new one) and posts the prompt. `workspace` preselects one ("New task" on a workspace, a fork's toast).
 */
export function NewConversation({
  workspace: initialWorkspace = "",
}: {
  workspace?: string | undefined;
} = {}) {
  const session = useSession();
  // Until the person's first message makes their first task, the placeholder says how to send (WEB-U-431).
  const noTasksYet = useNoTasksYet();
  const admin = session.data?.role === "admin";
  const teamsOn = session.data?.features.agent_teams ?? false;
  const workspaces = useWorkspaces();
  const [workspace, setWorkspace] = useState(initialWorkspace);
  const chosen = workspaces.data?.items.find((item) => item.id === workspace);
  // Asked for beside the session, not after it: one round trip before "+" can offer a profile, not two (WEB-U-196). A
  // signed-out answer is a 401, which goes to sign-in as the session's own does.
  const models = useModels();
  const templates = useTemplates();
  const profiles = useProfiles();
  const [selectedProfile, setProfile] = useState("");
  // A profile fixes the route and environment it names (ADR-0012); the pickers show them, disabled, with the reason.
  const profile =
    profiles.usable.find((item) => item.id === selectedProfile) ?? null;
  const [selectedTemplate, setTemplate] = useState("");
  // The list holds only offered environments, the default first; a choice that left it falls back (ADR-0032).
  const offered = templates.data?.items;
  const template =
    profile?.template ??
    (offered?.some((item) => item.name === selectedTemplate)
      ? selectedTemplate
      : offered?.[0]?.name) ??
    "";
  const [draft, setDraft] = useState("");
  const container = useRef<HTMLElement>(null);
  const t = useT();
  const [selected, setSelected] = useState("");
  const route =
    profile?.model_route ?? (selected || defaultRoute(models.data?.items));
  const setBy = profile
    ? t("picker.setByProfile", { name: profile.display_name })
    : undefined;
  // How much the agent thinks (ADR-0047): a level other than the route's default, or the one the profile sets.
  const [chosenLevel, setChosenLevel] = useState<string | null>(null);
  const reasoningOf = (name: string) =>
    models.data?.items.find((item) => item.name === name)?.reasoning;
  const reasoning = reasoningOf(route);
  const level = profile?.reasoning_level ?? chosenLevel;
  const action = useFirstMessage(
    route,
    template,
    workspace,
    // One that left the list is still what the person chose: the gateway refuses it again, and no task starts without it.
    profile ?? (selectedProfile ? { id: selectedProfile } : null),
    // Only a level the route offers: a profile can change the route under a choice made for another.
    chosenLevel && reasoning?.allowed.includes(chosenLevel)
      ? chosenLevel
      : null,
  );
  // The failed first message's Retry went with the focus (WEB-U-591): the box asks for it through its arrival, the
  // composer's one focus request, and not on a touch screen.
  const coarse = useCoarsePointer();
  const [askFocus, setAskFocus] = useState(false);
  const retryGone = useCallback(() => {
    if (!coarse) setAskFocus(true);
  }, [coarse]);
  const focusAsked = useCallback(() => setAskFocus(false), []);
  // A Desktop with a route that can't see images leaves the agent blind on the screen (a first-hour check before 17.0):
  // said where the person picks them (WEB-U-370).
  const blind =
    Boolean(
      offered
        ?.find((item) => item.name === template)
        ?.capabilities.includes("desktop"),
    ) &&
    models.data?.items.find((item) => item.name === route)?.vision === false;
  // The route a task would start on failed its latest check, or its server didn't answer its latest call: the task
  // would fail at once. Said before the first task, where the closed picker never says it (the GA check of the
  // published 18.3.2, 2 Dec 2026: a newcomer's only route, Ollama at localhost, failed the first task in 6 s; WEB-U-558).
  const routed = models.data?.items.find((item) => item.name === route);
  const failing = routed
    ? routed.answering === false
      ? "silent"
      : routed.verified === false
        ? "failed"
        : null
    : null;
  const routeName =
    routed && models.data
      ? (modelLabels(models.data.items, t).get(routed.name) ?? routed.name)
      : "";
  // §3 step 1b: files chosen here are held, then uploaded to the task once it exists.
  const attachments = useHeldAttachments(
    undefined,
    session.data?.limits.upload_bytes,
  );
  // What was read once stays good when a later read fails: only what never came is said.
  const unread = [session, models, templates].find((q) => q.isLoadingError);
  const error =
    unread === templates
      ? t("controls.environmentsFailed")
      : (unread?.error ?? null);
  const copying = chosen?.state === "forking";
  const ready = Boolean(route && template) && !copying;
  const failed = unread !== undefined;
  const loading = !failed && !(models.data && templates.data);
  // A prompt sent before both catalogues arrive is held visibly and sent once they do.
  const [held, setHeld] = useState<string | null>(null);
  async function send(text: string, handed = false) {
    setDraft("");
    if (!ready) {
      setHeld(text);
      return true;
    }
    const sent = await action.send(
      text,
      attachments.items.length > 0 ? attachments.uploadHeld : undefined,
      handed,
    );
    if (!sent) setDraft(text);
    else attachments.clear();
    return sent;
  }
  const released = useRef<string | null>(null);
  // Adjusted while rendering: the action takes over a released prompt, and loading that ends without a route or
  // environment returns the prompt to the draft beside the visible error.
  if (held !== null && (action.text === held || (!loading && !ready))) {
    setHeld(null);
    if (action.text !== held) setDraft(held);
  }
  useEffect(() => {
    if (held === null || loading || !ready || released.current === held) return;
    released.current = held;
    const text = held;
    // A prompt held for the catalogues takes its files along too.
    void action
      .send(
        text,
        attachments.items.length > 0 ? attachments.uploadHeld : undefined,
      )
      .then((sent) => {
        if (!sent) setDraft(text);
        else attachments.clear();
      });
  }, [action, attachments, held, loading, ready]);
  const shown = action.text ?? held;
  const filesLost = useUnsent({
    name: "new",
    account: session.data?.id,
    // A prompt held for the catalogues hasn't been sent.
    text: draft || (held ?? ""),
    setText: setDraft,
    sending: action.pending ? (action.text ?? "") : null,
    making: action.making,
    files: attachments.items.length > 0,
  });
  // The UI standard's composer on New task: the model and environment are its pickers; a workspace and an
  // agent profile come from its "+" as chips, each opening its picker at once and going back to the default by its ×.
  const id = useId();
  const [addingWorkspace, setAddingWorkspace] = useState(false);
  const [addingProfile, setAddingProfile] = useState(false);
  const showWorkspace = workspace !== "" || addingWorkspace;
  const showProfile = selectedProfile !== "" || addingProfile;
  const busy = Boolean(chosen?.lease) && !copying;
  /** What New task can't start without, in the order the composer says it. */
  const missing =
    models.data?.items.length === 0
      ? "models"
      : templates.data && !template
        ? "environments"
        : null;
  return (
    <section
      className="conversation-page conversation-start"
      aria-label={t("start.region")}
      ref={container}
    >
      <TabTitle>{t("tab.newTask", { product: APP_NAME })}</TabTitle>
      <ConversationBar
        title={t("shell.newTask")}
        // The model and environment in the top bar, as on a task's header (WEB-U-113).
        choices={
          <span
            role="group"
            aria-label={t("controls.choices")}
            className="header-choices"
          >
            <span className="choice-row">
              <ModelPicker
                placement="below-end"
                models={models.data?.items}
                route={route}
                onChange={(next) => {
                  setSelected(next);
                  // A level the new model doesn't offer goes back to its default.
                  if (
                    chosenLevel &&
                    !reasoningOf(next)?.allowed.includes(chosenLevel)
                  )
                    setChosenLevel(null);
                }}
                disabled={action.pending || Boolean(profile?.model_route)}
                disabledReason={profile?.model_route ? setBy : undefined}
                unavailable={models.isLoadingError}
              />
            </span>
            {reasoning && (
              <span className="choice-row">
                <ThinkingPicker
                  placement="below-end"
                  reasoning={reasoning}
                  level={level}
                  onChange={setChosenLevel}
                  disabled={action.pending || Boolean(profile?.reasoning_level)}
                  disabledReason={profile?.reasoning_level ? setBy : undefined}
                />
              </span>
            )}
            <span className="choice-row">
              <EnvironmentPicker
                placement="below-end"
                choices={templates.choices}
                value={template}
                onChange={setTemplate}
                disabled={action.pending || Boolean(profile?.template)}
                disabledReason={profile?.template ? setBy : undefined}
              />
            </span>
          </span>
        }
      />
      <div className={`start-body ${shown ? "has-prompt" : ""}`}>
        {!shown && <h2 className="type-display">{t("start.greeting")}</h2>}
        {shown && (
          <div className="start-prompt">
            <OptimisticMessage
              text={shown}
              failed={Boolean(action.error)}
              inBox={draft === shown}
              error={action.error}
              message={action.error ? notMade(action.error, t) : undefined}
              onRetry={(event) => {
                // Pressed with the focus on it: the box takes the focus while it is sent, and carries it on (WEB-U-591).
                const handed = document.activeElement === event?.currentTarget;
                if (action.text) void send(action.text, handed);
              }}
              onGone={retryGone}
            />
          </div>
        )}
        <ErrorMessage error={error} />
        {unread && (
          <RetryButton
            onRetry={() => {
              // Every list that never came, at once: a database that was gone failed them all (WEB-U-676).
              for (const query of [session, models, templates])
                if (query.isLoadingError) void query.refetch();
            }}
          />
        )}
        <Composer
          focusOnArrival={askFocus}
          onArrived={focusAsked}
          initial={!shown}
          keyHint={noTasksYet}
          attachments={attachments}
          route={route}
          filesLost={filesLost}
          value={draft}
          onChange={setDraft}
          run={{ id: null, status: "idle" }}
          sandbox="ready"
          sending={action.pending || held !== null}
          cancelling={false}
          onSend={send}
          onStop={() => Promise.resolve()}
          canSend={ready || (loading && !copying)}
          more={[
            {
              id: "workspace",
              label: t("start.addWorkspace"),
              icon: FolderOpen,
              onSelect: () => setAddingWorkspace(true),
            },
            ...(profiles.usable.length > 0
              ? [
                  {
                    id: "profile",
                    label: t("start.addProfile"),
                    icon: Bot,
                    onSelect: () => setAddingProfile(true),
                  },
                ]
              : []),
          ]}
          chips={
            showWorkspace || showProfile ? (
              <div
                className="composer-chips"
                role="group"
                aria-label={t("start.choices")}
              >
                {showWorkspace && (
                  // Its status sits right under the chip it is about (WEB-U-107).
                  <span className="composer-chip-item">
                    <span className="composer-chip">
                      <WorkspacePicker
                        workspaces={workspaces.data?.items}
                        value={workspace}
                        onChange={(value) => {
                          setWorkspace(value);
                          setAddingWorkspace(false);
                        }}
                        disabled={action.pending}
                        describedBy={[
                          `${id}-workspace-hint`,
                          ...(busy ? [`${id}-workspace-busy`] : []),
                        ].join(" ")}
                        defaultOpen={addingWorkspace}
                        onDismiss={() => setAddingWorkspace(false)}
                      />
                      {/* What a workspace is, for someone who has never met one. */}
                      <span hidden id={`${id}-workspace-hint`}>
                        {t("start.workspaceHint")}
                      </span>
                      <ChipRemove
                        name={t("start.removeWorkspace", {
                          name: chosen
                            ? workspaceName(chosen)
                            : t("workspaces.new"),
                        })}
                        onClick={() => {
                          setWorkspace("");
                          setAddingWorkspace(false);
                        }}
                      />
                    </span>
                    {busy && (
                      <span
                        className="type-small muted composer-chip-note"
                        id={`${id}-workspace-busy`}
                      >
                        {t("start.workspaceBusy")}
                      </span>
                    )}
                  </span>
                )}
                {showProfile && (
                  <span className="composer-chip">
                    <MenuButton
                      label={t("picker.profile")}
                      value={selectedProfile || "none"}
                      onChange={(value) => {
                        setProfile(value === "none" ? "" : value);
                        setAddingProfile(false);
                      }}
                      disabled={action.pending}
                      defaultOpen={addingProfile}
                      onDismiss={() => setAddingProfile(false)}
                      options={[
                        { id: "none", label: t("picker.noProfile") },
                        ...profiles.usable.map((item) => ({
                          id: item.id,
                          label: item.display_name,
                          ...(item.description
                            ? {
                                detail: (
                                  <span className="type-small muted">
                                    {item.description}
                                  </span>
                                ),
                              }
                            : {}),
                        })),
                      ]}
                    />
                    <ChipRemove
                      name={t("start.removeProfile", {
                        name: profile?.display_name ?? t("picker.noProfile"),
                      })}
                      onClick={() => {
                        setProfile("");
                        setAddingProfile(false);
                      }}
                    />
                  </span>
                )}
              </div>
            ) : null
          }
          disabledReason={
            copying
              ? t("start.workspaceCopying")
              : missing === "models"
                ? t(admin ? "start.noModelsAdmin" : "start.noModels")
                : missing === "environments"
                  ? t(
                      admin
                        ? "start.noEnvironmentsAdmin"
                        : "start.noEnvironments",
                    )
                  : null
          }
        />
        {/* The administrator adds a model or looks at the environments themselves, so is shown the way, never told to
            ask an administrator (WEB-U-317, as WEB-U-153 for the internet line). */}
        {admin && !copying && missing && (
          <p className="type-small start-internet">
            {missing === "models" ? (
              <Link href="/settings/models">{t("start.addModelRoute")}</Link>
            ) : (
              <Link href="/settings/environments">
                {t("start.openEnvironments")}
              </Link>
            )}
          </p>
        )}
        {blind && (
          <p className="type-small muted start-internet">
            {t("start.desktopBlind")}
          </p>
        )}
        {/* A failing route (WEB-U-558): an administrator gets the check, opened and run on Models; a member, who can't
            check it, is told to pick another model or ask (§7). */}
        {failing && (
          <p className="start-notice">
            <span className="start-notice-line">
              <Icon glyph={Info} size={16} />
              <span className="type-small muted start-notice-text">
                {t(
                  failing === "silent"
                    ? admin
                      ? "start.routeSilentAdmin"
                      : "start.routeSilentMember"
                    : admin
                      ? "start.routeFailedAdmin"
                      : "start.routeFailedMember",
                  { name: routeName },
                )}
              </span>
            </span>
            {admin && (
              <Link
                href={`/settings/models?check=${encodeURIComponent(route)}`}
                className="button start-notice-action"
                data-variant="ghost"
              >
                {t("start.checkRoute")}
              </Link>
            )}
          </p>
        )}
        {/* A fresh install reaches no site (WEB-U-119): said before a task fails on it. An administrator gets the way
            to allow sites (WEB-U-153); a member, who can't, is told to ask one, with no action (§7). */}
        {session.data?.internet === "none" && (
          <p className="start-notice">
            <span className="start-notice-line">
              <Icon glyph={Info} size={16} />
              <span className="type-small muted start-notice-text">
                {t(
                  session.data.role === "admin"
                    ? "start.noInternetAdmin"
                    : "start.noInternetMember",
                )}
              </span>
            </span>
            {session.data.role === "admin" && (
              <Link
                href="/settings/internet-access"
                className="button start-notice-action"
                data-variant="ghost"
              >
                {t("start.allowSites")}
              </Link>
            )}
          </p>
        )}
        {!shown && (
          <div className="example-tasks">
            {/* A general-purpose agent: examples for data, writing and code, not only code. On files the task has (a
                 chosen workspace that holds some), else from nothing (found before 17.0, WEB-U-128). */}
            {(chosen && (chosen.size_bytes ?? 0) > 0
              ? [
                  t("start.exampleExplain"),
                  t("start.exampleData"),
                  t("start.exampleWrite"),
                ]
              : [
                  t("start.exampleSpreadsheet"),
                  t("start.examplePlan"),
                  t("start.exampleScript"),
                ]
            )
              // With agent teams on, a team starts when a person asks a task to lead: one example says how (WEB-U-318).
              .concat(teamsOn ? [t("start.exampleTeam")] : [])
              .map((example) => (
                <Button
                  key={example}
                  variant="secondary"
                  onClick={() => {
                    setDraft(example);
                    container.current?.querySelector("textarea")?.focus();
                  }}
                >
                  {example}
                </Button>
              ))}
          </div>
        )}
      </div>
    </section>
  );
}
