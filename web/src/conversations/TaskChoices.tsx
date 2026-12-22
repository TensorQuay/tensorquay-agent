"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { memo, Suspense, useRef, useState } from "react";
import { createPortal } from "react-dom";

import type { Action } from "../api/action";
import { api, ApiError } from "../api/client";
import { useRequest } from "../api/use-request";
import { useT } from "../i18n/I18nProvider";
import type {
  Conversation,
  PatchConversation,
} from "../protocol/generated/api";
import { isWorking } from "../transcript/run-status";
import type { Transcript } from "../transcript/types";
import { Button } from "../ui/Button";
import { ErrorMessage } from "../ui/ErrorMessage";
import { IconAction } from "../ui/IconAction";
import { OpenedBoundary } from "../ui/PanelBoundary";
import { part } from "../ui/part";
import { Skeleton } from "../ui/Skeleton";

import { keepAnswered } from "./answered";
import { EnvironmentPicker } from "./EnvironmentPicker";
import { modelLabels } from "./model-labels";
import { ModelPicker } from "./ModelPicker";
import { levelInForce, levelName, ThinkingPicker } from "./ThinkingPicker";
import { useModels } from "./use-models";
import { useTemplates } from "./use-templates";

const EnvironmentChange = part(() =>
  import("./EnvironmentChange").then(
    ({ EnvironmentChange }) => EnvironmentChange,
  ),
);

/**
 * A task's model and environment, as two small pickers in the task header right of its title and status (corrected
 * on 30 Sep 2026, WEB-U-113): each opens below and applies at once; a new environment first asks to switch, under the
 * header. During a run, and where the task's profile fixes one (ADR-0012), a picker is disabled with the reason.
 */
// Memoised: the task's page re-renders on every keystroke in the message box; the pickers needn't (WEB-U-151).
export const TaskChoices = memo(Choices);

function Choices({
  conversation,
  transcript,
  sending = false,
  onSwitching,
  row,
}: {
  conversation: Conversation;
  transcript: Transcript;
  sending?: boolean;
  /** Whether an environment switch is under way (the composer holds the message meanwhile). */
  onSwitching?: ((pending: boolean) => void) | undefined;
  /** Where a failure is said: a row of its own under the header, over nothing (WEB-U-712). */
  row: HTMLElement | null;
}) {
  const cache = useQueryClient();
  const current = useQuery({
    queryKey: ["conversation", conversation.id],
    queryFn: ({ signal }) => api.conversation(conversation.id, signal),
    initialData: conversation,
    enabled: false,
  });
  const models = useModels();
  const templates = useTemplates();
  const request = useRequest();
  const action = useRef<{
    body: PatchConversation;
    fingerprint: string;
    request: Action<Conversation>;
  } | null>(null);
  const t = useT();
  // The record beside the transcript: a run the record says ended isn't working, however a held-back stream reads
  // (WEB-U-414, WEB-U-468).
  const busy =
    sending ||
    isWorking(
      transcript,
      current.data.run_status,
      current.data.last_activity_at,
    ) ||
    transcript.run.status === "queued" ||
    transcript.sandbox === "queued" ||
    transcript.sandbox === "creating";
  // The line a model switch earns, for the task it was made on: it goes with its Close, the next header change, the
  // next run (the person's next message) and another task (found in review on 21 Dec 2026).
  const [reset, setReset] = useState<{ task: string; text: string } | null>(
    null,
  );
  // A run (the person's next message) or another task takes the reset line away for good.
  if (reset && (busy || reset.task !== conversation.id)) setReset(null);
  // What must happen first; each language words the whole sentence around it.
  // Waiting only for the person's own idle sandbox to make room reads as starting.
  const blockedBy =
    transcript.sandbox === "queued" &&
    transcript.queue?.reason === "own_sandbox"
      ? "creating"
      : transcript.sandbox === "queued" || transcript.sandbox === "creating"
        ? transcript.sandbox
        : "running";
  // The chosen environment as it was listed: its question keeps any refusal in view after a refresh drops it
  // (ADR-0032).
  const [candidate, select] = useState<
    (typeof templates.choices)[number] | undefined
  >();
  const [switching, setSwitching] = useState(false);
  // A model switch that took the level back to the new model's default (ADR-0047): said once, under the header.
  // What the task's profile fixes (ADR-0012): shown disabled with the reason, never changed here.
  const profile = current.data.profile;
  const fixes = (field: "model_route" | "template" | "reasoning_level") =>
    Boolean(profile?.sets.includes(field));
  const setBy = profile
    ? t("picker.setByProfile", { name: profile.display_name })
    : undefined;
  async function update(body: PatchConversation) {
    setReset(null);
    const result = await request.run(async () => {
      const fingerprint = JSON.stringify(body);
      if (action.current?.fingerprint !== fingerprint)
        action.current = {
          body,
          fingerprint,
          request: api.updateConversation(conversation.id, body),
        };
      try {
        return await action.current.request.execute();
      } catch (error) {
        // A level alone is about thinking, a route about the model.
        const thinking = body.route === undefined;
        if (error instanceof ApiError && error.code === "run_active")
          throw new Error(
            t(
              thinking
                ? "controls.thinkingRunActive"
                : "controls.modelRunActive",
            ),
          );
        // A stale page changed what the task's profile fixes (ADR-0012).
        if (error instanceof ApiError && error.code === "set_by_profile")
          throw new Error(
            t(
              thinking
                ? "controls.profileSetsThinking"
                : "controls.profileSetsModel",
            ),
          );
        // A level the route no longer offers (ADR-0047): its list is read again.
        if (
          error instanceof ApiError &&
          error.details.some(
            (detail) =>
              detail.field === "reasoning_level" &&
              detail.reason === "level_not_allowed",
          )
        ) {
          void cache.invalidateQueries({ queryKey: ["models"] });
          throw new Error(t("controls.thinkingNotAllowed"));
        }
        throw error;
      }
    });
    if (!result.ok) return false;
    const line = resetLine(body, result.value);
    setReset(line ? { task: conversation.id, text: line } : null);
    keepAnswered(cache, result.value);
    void cache.invalidateQueries({ queryKey: ["conversations"] });
    action.current = null;
    return true;
  }
  // The models' levels, for the route the task is on.
  const reasoningOf = (route: string) =>
    models.data?.items.find((item) => item.name === route)?.reasoning;
  const reasoning = reasoningOf(current.data.model_route);
  /** The line a model switch earns when it took the task's own level back to the new model's default. */
  function resetLine(body: PatchConversation, answer: Conversation) {
    if (body.route === undefined) return null;
    const before = current.data.reasoning_level;
    const after = reasoningOf(answer.model_route);
    if (!before || answer.reasoning_level || !after) return null;
    return t("controls.thinkingReset", {
      level: levelName(levelInForce(after, null), t),
      model:
        modelLabels(models.data?.items ?? [], t).get(answer.model_route) ??
        answer.model_route,
    });
  }
  // A list read again without an answer is still here: only one that never came is worth words.
  const failed =
    templates.isLoadingError || request.error !== null || models.isLoadingError;
  return (
    <>
      <span
        role="group"
        aria-label={t("controls.choices")}
        // A task's own choices: on a phone, a quiet line under its title (WEB-U-154).
        className="header-choices task-choices"
      >
        <span className="choice-row">
          <ModelPicker
            placement="below-end"
            models={models.data?.items}
            route={current.data.model_route}
            disabled={
              busy || request.pending || switching || fixes("model_route")
            }
            disabledReason={
              busy
                ? t("controls.modelBlocked", { reason: blockedBy })
                : fixes("model_route")
                  ? setBy
                  : undefined
            }
            unavailable={models.isLoadingError}
            onChange={(route) => {
              void update({ route });
            }}
          />
        </span>
        {reasoning && (
          <span className="choice-row" data-yield="">
            <ThinkingPicker
              placement="below-end"
              reasoning={reasoning}
              level={current.data.reasoning_level}
              disabled={
                busy || request.pending || switching || fixes("reasoning_level")
              }
              disabledReason={
                busy
                  ? t("controls.thinkingBlocked", { reason: blockedBy })
                  : fixes("reasoning_level")
                    ? setBy
                    : undefined
              }
              onChange={(level) => {
                void update({ reasoning_level: level });
              }}
            />
          </span>
        )}
        <span className="choice-row">
          <EnvironmentPicker
            placement="below-end"
            choices={templates.choices}
            value={current.data.template}
            onChange={(id) => {
              setReset(null);
              select(templates.choices.find((choice) => choice.id === id));
            }}
            disabled={busy || request.pending || switching || fixes("template")}
            disabledReason={
              busy
                ? t("controls.environmentBlocked", { reason: blockedBy })
                : fixes("template")
                  ? setBy
                  : undefined
            }
          />
        </span>
      </span>
      {(reset || candidate) && (
        // Floating under the header, so the transcript on screen does not move (§5b, WEB-U-031).
        <div className="choices-notice stack">
          {reset && (
            <div className="choices-reset">
              <p className="type-small">{reset.text}</p>
              <IconAction
                glyph={X}
                name={t("common.close")}
                tip={t("common.close")}
                onClick={() => setReset(null)}
              />
            </div>
          )}
          {candidate && (
            <OpenedBoundary
              onClose={() => select(undefined)}
              onRetry={() => select(candidate)}
            >
              <Suspense
                fallback={
                  <Skeleton label={t("controls.openingEnvironmentChange")} />
                }
              >
                <EnvironmentChange
                  key={candidate.id}
                  conversation={current.data}
                  choice={candidate}
                  busy={busy || request.pending}
                  onClose={() => select(undefined)}
                  onPending={(pending) => {
                    setSwitching(pending);
                    onSwitching?.(pending);
                  }}
                />
              </Suspense>
            </OpenedBoundary>
          )}
        </div>
      )}
      {failed &&
        row &&
        createPortal(
          <div className="choices-failed">
            <ErrorMessage
              error={
                templates.isLoadingError
                  ? t("controls.environmentsFailed")
                  : null
              }
            />
            {templates.isLoadingError && (
              <Button
                variant="secondary"
                onClick={() => void templates.refetch()}
              >
                {t("controls.reloadEnvironments")}
              </Button>
            )}
            <ErrorMessage
              error={
                request.error ?? (models.isLoadingError ? models.error : null)
              }
            />
            {(request.error || models.isLoadingError) && (
              <Button
                variant="secondary"
                onClick={() => {
                  if (request.error && action.current)
                    void update(action.current.body);
                  else void models.refetch();
                }}
              >
                {t("common.tryAgain")}
              </Button>
            )}
          </div>,
          row,
        )}
    </>
  );
}
