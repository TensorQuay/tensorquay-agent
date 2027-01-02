import Link from "next/link";
import { Fragment, lazy, Suspense, useEffect, useRef, useState } from "react";

import type { SentAttachments as SentList } from "../files/SentAttachments";
import { useT } from "../i18n/I18nProvider";
import { GoBackButton } from "../left-out/GoBackButton";
import { GoingBack, useGoBack, type Layer } from "../left-out/going-back";
import { NO_PARTS } from "../left-out/parts";
import { ToldLeftOut } from "../left-out/ToldLeftOut";
import { isSince, partsOf, TurnList } from "../left-out/TurnList";
import { Button } from "../ui/Button";
import { PanelBoundary } from "../ui/PanelBoundary";
import { part } from "../ui/part";
import { Skeleton } from "../ui/Skeleton";

import { ActivityGroup } from "./ActivityGroup";
import { KeyUseLine } from "./ActivityLine";
import { AnswerFiles } from "./answer-files";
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

// What a refused message's turn advises, and bringing back what can't be read any more (ADR-0048): only such a turn loads
// them.
const RefusedNext = part(() =>
  import("../left-out/RefusedNext").then(({ RefusedNext }) => RefusedNext),
);
const TryAgain = part(() =>
  import("../left-out/TryAgain").then(({ TryAgain }) => TryAgain),
);
const BringBack = part(() =>
  import("../left-out/BringBack").then(({ BringBack }) => BringBack),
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

/**
 * A run's changes, read on a press and busy meanwhile: Try again where they couldn't be read (WEB-U-824), or the first
 * read where the page may not ask by itself (WEB-U-826).
 */
function ReadAgain({
  run,
  resting,
  onRead,
}: {
  run: string;
  resting: boolean;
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
      {t(resting ? "summary.filesResting" : "common.tryAgain")}
    </Button>
  );
}

/** The code of a run whose task has a choice that can't be read (WEB-U-756). */
const UNREADABLE = "left_out_unreadable";
/** Whether going back, or bringing back, is what helps after this turn: said with its own words under the newest. */
const helps = ({ code, failure }: TurnView) =>
  failure === "refused" || code === UNREADABLE;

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
  watching = 0,
  admin = false,
  leftOut = NO_PARTS,
  going = null,
}: TranscriptViewProps) {
  const t = useT();
  // A message stands here: its answer will need the parser.
  useEffect(warmMarkdown, []);
  const turns = present(transcript, t, changedFiles);
  // What the person left out of the task folds; the newest turn is then the last one that is in (ADR-0048).
  const out = partsOf(turns, leftOut);
  const newest = out.lastIndexOf(null);
  // From here on no run ended well: a report or another task's message that failed has no answer yet (WEB-U-812).
  const answered = turns.findLastIndex(
    (turn, index) => turn.status === "completed" && !out[index],
  );
  /** What a failed turn is that no person sent and nothing has answered since. */
  const unanswered = (turn: TurnView, index: number) =>
    turn.status === "failed" && index > answered && !out[index]
      ? turn.prompt?.origin?.kind
      : undefined;
  const layer = useRef<Layer>(null);
  const goBack = useGoBack(going, layer);
  const now = useToday();
  const { before, rest } = placeLines(
    turns.map((turn) => turn.startedAt),
    lines,
  );
  return (
    <TurnList
      turns={turns}
      out={out}
      goBack={goBack}
      since={(turn, part) => (
        <Notices
          notices={turn.notices.filter((notice) => isSince(notice, part))}
          templateNames={templateNames}
        />
      )}
    >
      {turns.map((turn, index) => (
        <Fragment key={turn.id}>
          <LineRun lines={before[index]} />
          <article
            className="conversation-turn stack"
            // A part that is brought back gives its first turn the focus (WEB-U-740).
            data-turn={turn.id}
            tabIndex={-1}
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
                    older: (count) => t("prompt.watcherOlder", { count }),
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
              <AnswerFiles
                conversationId={conversationId}
                onOpenFile={onOpenFile}
                endedAt={turn.endedAt}
              >
                <ActivityGroup
                  turn={turn}
                  viewer={viewer}
                  wordsWait={wordsWait}
                />
              </AnswerFiles>
            )}
            <Notices
              notices={turn.notices.filter(
                (notice) => !notice.late && !isSince(notice, out[index]),
              )}
              templateNames={templateNames}
            />
            {turn.answer.map((answer) => (
              <div
                key={answer.id}
                className="markdown-answer markdown-body assistant-text"
              >
                <AnswerFiles
                  conversationId={conversationId}
                  onOpenFile={onOpenFile}
                  endedAt={turn.endedAt}
                >
                  <DeferredMarkdown
                    text={answer.text}
                    caret={answer.streaming}
                  />
                </AnswerFiles>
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
                    data-tone={
                      turn.status === "failed"
                        ? "danger"
                        : turn.outcome.seen
                          ? undefined
                          : "muted"
                    }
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
                {unanswered(turn, index) &&
                  `${t(
                    unanswered(turn, index) === "watcher"
                      ? "prompt.reportOpen"
                      : "prompt.messageOpen",
                  )} `}
                {(index === newest && turn.status === "failed" && failedNext) ||
                  (turn.failure === "refused" && !out[index] ? (
                    <PanelBoundary
                      fallback={() =>
                        admin ? turn.outcome?.admin : turn.outcome?.next
                      }
                    >
                      <Suspense
                        fallback={
                          admin ? turn.outcome.admin : turn.outcome.next
                        }
                      >
                        <RefusedNext {...{ turns, index, out, admin }} />
                      </Suspense>
                    </PanelBoundary>
                  ) : unanswered(turn, index) && turn.failure === "passing" ? (
                    // No person can send it again: it stands in the history, and the next message brings it along.
                    t("prompt.openNext")
                  ) : admin ? (
                    turn.outcome.admin
                  ) : (
                    turn.outcome.next
                  ))}
                {index === newest &&
                  turn.outcome.timeUp &&
                  watching > 0 &&
                  ` ${t("fail.watcherGoesOn", { count: watching })}`}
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
            {going &&
              index === newest &&
              // Refused for what it says, or for a choice that can't be read, the same fails again: going back or bringing
              // back helps there, and stands below. A lead goes on by itself.
              !helps(turn) &&
              (turn.failure === "passing" ||
                turn.failure === "action_needed") &&
              !failedNext &&
              going.task.team?.role !== "member" && (
                <PanelBoundary>
                  <Suspense fallback={null}>
                    <TryAgain going={going} />
                  </Suspense>
                </PanelBoundary>
              )}
            {goBack && index === newest && helps(turn) && (
              <div className="row">
                {turn.code === UNREADABLE ? (
                  <PanelBoundary>
                    <Suspense fallback={null}>
                      <BringBack part={null} goBack={goBack} />
                    </Suspense>
                  </PanelBoundary>
                ) : (
                  <GoBackButton
                    turns={turns}
                    index={index}
                    out={out}
                    goBack={goBack}
                    whole
                  />
                )}
              </div>
            )}
            {(turn.summary || turn.endedAt) && (
              <div className="turn-footer">
                <RunEnded
                  status={turn.status}
                  silent={turn.status === "completed" && turn.outcome !== null}
                  at={turn.endedAt}
                  now={now}
                />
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
                {!out[index] &&
                  (turn.unreadRun ?? turn.restingRun) &&
                  onReadChanges && (
                    <ReadAgain
                      run={turn.unreadRun ?? turn.restingRun ?? ""}
                      resting={turn.unreadRun === null}
                      onRead={onReadChanges}
                    />
                  )}
                {out[index] ? null : turn.wrote && onOpenFile ? (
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
                {goBack && !(index === newest && helps(turn)) && (
                  <GoBackButton
                    turns={turns}
                    index={index}
                    out={out}
                    goBack={goBack}
                  />
                )}
              </div>
            )}
            {index === newest &&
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
              notices={turn.notices.filter(
                (notice) => notice.late && !isSince(notice, out[index]),
              )}
              templateNames={templateNames}
            />
          </article>
        </Fragment>
      ))}
      <LineRun lines={rest} />
      {(transcript.taskKeys ?? transcript.taskRefused) && (
        // Refusals made while no run was going, e.g. a process left behind calling after its run (ADR-0037).
        <section
          className="transcript-notice"
          aria-label={t("activity.outsideRuns")}
        >
          <p className="type-small muted">{t("activity.outsideRuns")}</p>
          <ul className="activity-lines">
            {transcript.taskKeys?.map((use, index) => (
              <KeyUseLine use={use} viewer={viewer} key={index} />
            ))}
            {transcript.taskRefused?.map((copy, index) => (
              <li className="type-small muted" key={`refused-${index}`}>
                {noticeText(copy, t)}
              </li>
            ))}
          </ul>
        </section>
      )}
      {transcript.leftOut && conversationId && (
        <ToldLeftOut id={conversationId} told={transcript.leftOut} />
      )}
      {going && goBack && (
        <GoingBack
          ref={layer}
          going={going}
          goBack={goBack}
          transcript={transcript}
          leftOut={leftOut}
        />
      )}
    </TurnList>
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
