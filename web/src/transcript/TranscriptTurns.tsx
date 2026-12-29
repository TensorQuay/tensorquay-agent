import Link from "next/link";
import { Fragment, lazy, Suspense, useEffect, useState } from "react";

import type { SentAttachments as SentList } from "../files/SentAttachments";
import { useT } from "../i18n/I18nProvider";
import { Button } from "../ui/Button";
import { PanelBoundary } from "../ui/PanelBoundary";
import { part } from "../ui/part";
import { Skeleton } from "../ui/Skeleton";

import { ActivityGroup } from "./ActivityGroup";
import { KeyUseLine } from "./ActivityLine";
import { connectorRefused } from "./connector-call";
import { DeferredMarkdown, warmMarkdown } from "./DeferredMarkdown";
import { noticeText } from "./notice-copy";
import { shownText } from "./origin-text";
import { present, type TurnView } from "./present";
import { RecordedSummary } from "./RecordedSummary";
import type { SwitchedModel as Switched } from "./SwitchedModel";
import {
  type Line,
  LineRun,
  placeLines,
  type TranscriptViewProps,
} from "./TranscriptView";
import { fileName } from "./turn-summary";
import { MessageTime, RunEnded, saysEnd, useToday } from "./turn-time";
import "./turns-catalogue";

// A helper's brief from its lead (ADR-0034, WEB-U-223): only a helper's first turn has one, so its card and copy load
// with it, off every other task page's first load (WEB-U-014).
const BriefCard = part(() =>
  import("../teams/BriefCard").then(({ BriefCard }) => BriefCard),
);
// A message's files and pictures (WEB-U-464): only a message that has files loads them, off the first load of every
// task page (WEB-U-014). Where their code can't load (a tab older than an upgrade, a dropped connection), the message
// names its files in plain words, as it always did, and the transcript stays.
const SentAttachments = lazy(() =>
  import("../files/SentAttachments").then(
    ({ SentAttachments }) => ({ default: SentAttachments }),
    (): { default: typeof SentList } => ({
      default: ({ paths }) => (
        <p className="type-small muted">{paths.map(fileName).join(", ")}</p>
      ),
    }),
  ),
);

// A model that took over, named as the picker does (WEB-U-844): few tasks have one, so it loads with the first. Where its
// code can't load, the line keeps the names the run recorded.
const SwitchedModel = lazy(() =>
  import("./SwitchedModel").then(
    ({ SwitchedModel }) => ({ default: SwitchedModel }),
    (): { default: typeof Switched } => ({
      default: function Recorded(names) {
        return useT()("notice.routeFallback", names);
      },
    }),
  ),
);

/** Whether a turn's outcome is a plain "Stopped.", which its end line says too, with the time (WEB-U-652). */
const onlyStopped = (turn: TurnView, stopped: string) =>
  turn.status === "cancelled" &&
  saysEnd(turn.endedAt) &&
  turn.outcome?.reason === stopped &&
  !turn.outcome.next &&
  !turn.outcome.provider &&
  !turn.outcome.engine &&
  !turn.outcome.code;

/** Try again for a run whose changes couldn't be read, busy while they are read (WEB-U-824). */
function ReadAgain({
  run,
  onRead,
}: {
  run: string;
  onRead: (run: string) => Promise<void>;
}) {
  const t = useT();
  const [reading, setReading] = useState(false);
  return (
    <Button
      variant="ghost"
      loading={reading}
      onClick={() => {
        setReading(true);
        void onRead(run).finally(() => setReading(false));
      }}
    >
      {t("common.tryAgain")}
    </Button>
  );
}

/** One empty list for every transcript without lines, so the memo holds. */
const NO_LINES: readonly Line[] = [];

/**
 * Renders a turn as prompt, activity, answer and summary, identically for live delivery and replay. Loaded with the
 * first turn (WEB-U-473): a task page's first scripts hold no turn renderer, and no turn's copy.
 */
export function TranscriptTurns({
  transcript,
  wordsWait = false,
  templateNames = {},
  changedFiles,
  onOpenChanges,
  onReadChanges,
  onFollowUp,
  onOpenFile,
  conversationId,
  viewer = null,
  lines = NO_LINES,
  failedNext = null,
  admin = false,
}: TranscriptViewProps) {
  const t = useT();
  // A message stands here: its answer will need the parser.
  useEffect(warmMarkdown, []);
  const turns = present(transcript, t, changedFiles);
  const now = useToday();
  const { before, rest } = placeLines(
    turns.map((turn) => turn.startedAt),
    lines,
  );
  return (
    <div className="transcript-items" data-testid="transcript">
      {turns.map((turn, index) => (
        <Fragment key={turn.id}>
          <LineRun lines={before[index]} />
          <article
            className="conversation-turn stack"
            aria-label={t("turn.label")}
          >
            {turn.prompt?.brief && (
              <PanelBoundary>
                <Suspense
                  fallback={<Skeleton label={t("team.briefLoading")} />}
                >
                  <BriefCard brief={turn.prompt.brief} />
                </Suspense>
              </PanelBoundary>
            )}
            {turn.prompt?.wake && (
              <p className="transcript-notice type-small muted">
                {t("notice.wakeTeam")}
              </p>
            )}
            {turn.prompt?.channelWake && (
              <p className="transcript-notice type-small muted">
                {t("notice.wakeChannel")}
              </p>
            )}
            {turn.prompt?.origin && (
              <article
                className="origin-message"
                aria-label={
                  turn.prompt.origin.kind === "watcher"
                    ? t("prompt.watcher", {
                        watcher: turn.prompt.origin.watcher,
                      })
                    : t("prompt.fromTask", { title: turn.prompt.origin.title })
                }
              >
                <p className="origin-label type-small muted">
                  {turn.prompt.origin.kind === "watcher"
                    ? t("prompt.watcher", {
                        watcher: turn.prompt.origin.watcher,
                      })
                    : t("prompt.fromTask", { title: turn.prompt.origin.title })}
                </p>
                <p className="message-text">
                  {shownText(turn.prompt.text, turn.prompt.origin, {
                    ended: t("prompt.watcherEnded"),
                    stderr: t("prompt.watcherStderr"),
                    limited: (limit) => t("prompt.watchersLimited", { limit }),
                  })}
                </p>
                {turn.prompt.attachments.length > 0 && (
                  <Suspense fallback={null}>
                    <SentAttachments
                      paths={turn.prompt.attachments}
                      conversationId={conversationId}
                      onOpenFile={onOpenFile}
                    />
                  </Suspense>
                )}
              </article>
            )}
            {turn.prompt &&
              !turn.prompt.brief &&
              !turn.prompt.wake &&
              !turn.prompt.channelWake &&
              !turn.prompt.origin && (
                <article
                  className="user-message"
                  aria-label={t("prompt.yours")}
                >
                  <p className="message-text">{turn.prompt.text}</p>
                  {turn.prompt.attachments.length > 0 && (
                    <Suspense fallback={null}>
                      <SentAttachments
                        paths={turn.prompt.attachments}
                        conversationId={conversationId}
                        onOpenFile={onOpenFile}
                      />
                    </Suspense>
                  )}
                </article>
              )}
            {turn.prompt && (
              <MessageTime
                at={turn.prompt.at}
                now={now}
                side={
                  turn.prompt.brief ||
                  turn.prompt.wake ||
                  turn.prompt.channelWake ||
                  turn.prompt.origin
                    ? "agent"
                    : "person"
                }
              />
            )}
            {(turn.activities.length > 0 ||
              turn.work.length > 0 ||
              turn.retries.length > 0 ||
              turn.runKeys.length > 0 ||
              turn.status === "running") && (
              <ActivityGroup
                turn={turn}
                viewer={viewer}
                wordsWait={wordsWait}
              />
            )}
            <Notices
              notices={turn.notices.filter(({ late }) => !late)}
              templateNames={templateNames}
            />
            {turn.answer.map((answer) => (
              <div
                key={answer.id}
                className="markdown-answer markdown-body assistant-text"
              >
                <DeferredMarkdown text={answer.text} caret={answer.streaming} />
              </div>
            ))}
            {turn.outcome && !onlyStopped(turn, t("summary.cancelled")) && (
              <p className="turn-outcome">
                {/* The provider's own words lead when it gave any; the classification is then the code line. */}
                {turn.outcome.provider ? (
                  <span data-tone="danger">
                    <ProviderWords
                      text={turn.outcome.provider}
                      label={t("notice.providerSaid")}
                    />
                  </span>
                ) : (
                  <span
                    data-tone={turn.status === "failed" ? "danger" : "muted"}
                  >
                    {turn.outcome.reason}
                  </span>
                )}{" "}
                {turn.outcome.engine && (
                  <>
                    <EngineWords
                      text={turn.outcome.engine}
                      label={t("fail.engineSaid")}
                    />{" "}
                  </>
                )}
                {(index === turns.length - 1 &&
                  turn.status === "failed" &&
                  failedNext) ||
                  (admin ? turn.outcome.admin : turn.outcome.next)}
                {turn.outcome.code && (
                  <>
                    {" "}
                    <span className="turn-code type-small muted">
                      {t("summary.code", { code: turn.outcome.code })}
                    </span>
                  </>
                )}
              </p>
            )}
            {(turn.summary || turn.endedAt) && (
              <div className="turn-footer">
                <RunEnded status={turn.status} at={turn.endedAt} now={now} />
                {turn.summary && (
                  <p
                    className="turn-summary type-label muted"
                    title={turn.summaryDetails ?? undefined}
                  >
                    {turn.wrote ? (
                      // The one file it wrote, by name, with Open for its preview.
                      t("summary.wrote", {
                        kind: turn.wroteKind,
                        name: fileName(turn.wrote),
                      })
                    ) : (
                      <RecordedSummary text={turn.summary} />
                    )}
                  </p>
                )}
                {turn.summaryDetails && (
                  // The tooltip's details, for screen readers: a title alone reaches few of them (WEB-U-461).
                  <p className="sr-only">{turn.summaryDetails}</p>
                )}
                {turn.unreadRun && onReadChanges && (
                  <ReadAgain run={turn.unreadRun} onRead={onReadChanges} />
                )}
                {turn.wrote && onOpenFile ? (
                  <Button
                    variant="ghost"
                    // Named for its file, so a transcript has no row of identical "Open" buttons.
                    aria-label={t("followUp.open", {
                      name: fileName(turn.wrote),
                    })}
                    onClick={() => turn.wrote && onOpenFile(turn.wrote)}
                  >
                    {t("done.open")}
                  </Button>
                ) : (
                  turn.openChanges &&
                  onOpenChanges && (
                    <Button variant="ghost" onClick={onOpenChanges}>
                      {t("done.openChanges")}
                    </Button>
                  )
                )}
              </div>
            )}
            {index === turns.length - 1 &&
              turn.followUps.length > 0 &&
              onFollowUp &&
              onOpenFile && (
                <div
                  role="group"
                  aria-label={t("done.whatNext")}
                  className="turn-follow-ups"
                >
                  {turn.followUps.map((next) =>
                    next.kind === "send" ? (
                      <Button
                        key={next.key}
                        variant="secondary"
                        onClick={() => onFollowUp(t(next.key))}
                      >
                        {t(next.key)}
                      </Button>
                    ) : (
                      // A chart or a document it made, opened in the files panel.
                      <Button
                        key={next.path}
                        variant="secondary"
                        onClick={() => onOpenFile(next.path)}
                      >
                        {next.chart
                          ? t("followUp.openChart")
                          : t("followUp.open", { name: fileName(next.path) })}
                      </Button>
                    ),
                  )}
                </div>
              )}
            <Notices
              notices={turn.notices.filter(({ late }) => late)}
              templateNames={templateNames}
            />
          </article>
        </Fragment>
      ))}
      <LineRun lines={rest} />
      {transcript.taskKeys && transcript.taskKeys.length > 0 && (
        // Refusals made while no run was going, e.g. a process left behind calling after its run (ADR-0037).
        <section
          className="transcript-notice"
          aria-label={t("activity.outsideRuns")}
        >
          <p className="type-small muted">{t("activity.outsideRuns")}</p>
          <ul className="activity-lines">
            {transcript.taskKeys.map((use, index) => (
              <KeyUseLine use={use} viewer={viewer} key={index} />
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

/** The task's own lines in a turn: those on the way to its answer above it, those that came after it below. */
function Notices({
  notices,
  templateNames,
}: {
  notices: TurnView["notices"];
  templateNames: Readonly<Record<string, string>>;
}) {
  const t = useT();
  // A connector's later line replaces its earlier one in the same run (WEB-U-721).
  const last = new Map(
    notices.map((notice) => [connectorOut(notice)?.connector, notice]),
  );
  return notices.map((notice) => {
    const out = connectorOut(notice);
    if (out)
      return last.get(out.connector) === notice ? (
        <ConnectorOut key={notice.id} {...out} />
      ) : null;
    const models = tookOver(notice);
    return (
      <p className="transcript-notice type-small muted" key={notice.id}>
        {notice.template ? (
          t("notice.switched", {
            template: templateNames[notice.template] ?? notice.template,
          })
        ) : models ? (
          <Suspense fallback={null}>
            <SwitchedModel {...models} />
          </Suspense>
        ) : (
          noticeText(notice.copy, t)
        )}
        {notice.provider && (
          <ProviderWords
            text={notice.provider}
            label={t("notice.providerSaid")}
          />
        )}
      </p>
    );
  });
}

/** The connector a notice says can't be used, and its code; null for any other notice. */
const connectorOut = ({ copy }: TurnView["notices"][number]) =>
  "connector" in copy ? copy : null;

/** The two models of a notice that one took over from the other, as the run recorded them; null for any other notice. */
const tookOver = ({ copy }: TurnView["notices"][number]) =>
  "key" in copy && copy.key === "notice.routeFallback"
    ? { from: String(copy.values?.from), to: String(copy.values?.to) }
    : null;

/** Why the agent can't use a connector in this run, as a failed call says it; nothing for a code that isn't one's. */
function ConnectorOut({
  connector,
  code,
}: {
  connector: string;
  code: string;
}) {
  const t = useT();
  const refusal = connectorRefused(code);
  if (!refusal) return null;
  const text = t(refusal.key, { connector });
  return (
    <p className="transcript-notice type-small muted">
      {refusal.link ? (
        <Link href="/settings/keys" className="activity-link">
          {text}
        </Link>
      ) : (
        text
      )}
    </p>
  );
}

/**
 * A decision engine's own reason for stopping (WEB-U-328): quoted, a text child only, never Markdown or HTML, and
 * isolated so right-to-left text cannot reorder the label around it, as the provider's words are.
 */
function EngineWords({ text, label }: { text: string; label: string }) {
  return (
    <span className="engine-words">
      {label}{" "}
      <bdi dir="auto">
        <q>{text}</q>
      </bdi>
    </span>
  );
}

/**
 * The provider's own words (WEB-U-055): a text child only, never Markdown or HTML, isolated so right-to-left text
 * cannot reorder the label around it.
 */
function ProviderWords({ text, label }: { text: string; label: string }) {
  return (
    <span className="provider-words">
      {label} <bdi dir="auto">{text}</bdi>
    </span>
  );
}
