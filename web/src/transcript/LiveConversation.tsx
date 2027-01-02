"use client";

import { useQueryClient } from "@tanstack/react-query";
import { BookOpen } from "lucide-react";
import {
  Fragment,
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";

import { api } from "../api/client";
import { ApiError } from "../api/error";
import { useSession } from "../auth/use-session";
import { ConversationControls } from "../conversations/ConversationControls";
import { TaskChoices } from "../conversations/TaskChoices";
import { useTemplates } from "../conversations/use-templates";
import { FilesToggle } from "../files/FilesToggle";
import { LazyFilesPanel } from "../files/LazyFilesPanel";
import { useAttachments } from "../files/use-attachments";
import { useChangedFiles, useReadChanges } from "../files/use-changed-files";
import { useFilesPanel } from "../files/use-files-panel";
import { useTaskLayout } from "../files/use-task-layout";
import { useWorkspaceEmpty } from "../files/use-workspace-empty";
import { useT } from "../i18n/I18nProvider";
import { sentenceGap } from "../i18n/sentences";
import type { Going } from "../left-out/go-back";
import { counted, NO_PARTS } from "../left-out/parts";
import type { Conversation, QueuedMessage } from "../protocol/generated/api";
import {
  actedOnDesktop,
  actingOnDesktop,
  screenOffered,
} from "../screen/on-desktop";
import { NO_SCREEN, UNREAD_SCREEN } from "../screen/outputs";
import { ScreenToggle } from "../screen/ScreenToggle";
import { useKeepSignIn } from "../screen/use-keep-sign-in";
import { LostBand } from "../shell/LostBand";
import { AskAgain } from "../ui/AskAgain";
import { ErrorMessage } from "../ui/ErrorMessage";
import { OverlayScrollbar } from "../ui/OverlayScrollbar";
import { PanelBoundary } from "../ui/PanelBoundary";
import { part } from "../ui/part";
import { Skeleton } from "../ui/Skeleton";
import { useUnsent } from "../unsent/use-unsent";

import {
  actionFailure,
  failureSentence,
  notStopped,
  requestFailureMessage,
} from "./action-failure";
import { CannotRun } from "./CannotRun";
import { useArrivedFocus } from "./carried-focus";
import { Composer } from "./Composer";
import { DesktopSwitchContext, type DesktopSwitch } from "./desktop-switch";
import {
  desktopWordsState,
  loadDesktopWords,
  onDesktopWords,
} from "./desktop-words-state";
import { FollowControl } from "./FollowControl";
import { holdsBack, keptUnstarted, onCards, startFailure } from "./not-started";
import { noticeText } from "./notice-copy";
import { OptimisticMessage } from "./OptimisticMessage";
import { carriesOnNext, composerReason, stoppedBefore } from "./presentation";
import { RefusedModel } from "./RefusedModel";
import { isWorking, recordedRun, runEnded } from "./run-status";
import { RunSentence } from "./RunStatus";
import { startedTeam } from "./started-team";
import { useTeamSlot } from "./team-slot";
import { TranscriptView } from "./TranscriptView";
import { useActions } from "./use-actions";
import { useFollow } from "./use-follow";
import { gatewayTurn, listHeld, useHeldMessages } from "./use-held";
import { useKeyUses, withKeyUses } from "./use-key-uses";
import type { FirstMessage } from "./use-prompt";
import { useRefusedSites, withRefusedSites } from "./use-refused-sites";
import { useTranscript } from "./use-transcript";
import { useWatchers } from "./use-watchers";
import { useWorkspaceWatched } from "./use-workspace-watched";

// The watchers' bar (ADR-0042): only a task with a running watcher loads it and its copy, off the first load of every
// other task page (WEB-U-014). Where its code can't load (a tab older than an upgrade, a dropped connection), the bar
// stays away and the transcript stays; the next load shows it.
const WatchersBar = lazy(() =>
  import("./WatchersBar").then(
    ({ WatchersBar }) => ({ default: WatchersBar }),
    () => ({ default: () => null }),
  ),
);

// A Desktop's notices, and its Screen tab opening by itself: only such a task loads them (WEB-U-749).
const ScreenLayer = part(() =>
  import("../screen/ScreenLayer").then(({ ScreenLayer }) => ScreenLayer),
);

/** Wires one conversation's store and actions while keeping status announcements separate from text. */
export function LiveConversation({
  conversation,
  initialMessage = null,
}: {
  conversation: Conversation;
  initialMessage?: FirstMessage | null;
}) {
  const { transcript, connection, opening } = useTranscript(
    conversation.id,
    conversation,
  );
  // What the person left out of the task (ADR-0048), by its record, which takes the stream's newer word below.
  const leftOut = conversation.left_out ?? NO_PARTS;
  // What goes on now, for the header, the box and Stop: never an old run that only passes by as the history loads, nor one
  // that is left out (WEB-U-737).
  const loaded = opening ?? transcript;
  const now = useMemo(() => counted(loaded, leftOut), [loaded, leftOut]);
  // ADR-0037: the task's stored key uses, on their steps or once for their run (a page opened later).
  const keyUses = useKeyUses(conversation.id);
  // The sites refused to its commands, also while nobody had the page open (WEB-U-880).
  const refused = useRefusedSites(conversation.id, transcript.egress);
  const placed = useMemo(
    () => withRefusedSites(withKeyUses(transcript, keyUses), refused),
    [transcript, keyUses, refused],
  );
  const cache = useQueryClient();
  // New task's box carried its focus here (WEB-U-579): the box takes it on arrival, once.
  const arrival = useArrivedFocus(conversation.id);
  // WEB-U-081: the gateway's short name for the task, live: the header and the tab read the task, the sidebar its list.
  // A title the person chose is theirs; the gateway never sends one then, and a crossing name doesn't replace it.
  const named = transcript.title;
  useEffect(() => {
    if (!named) return;
    const key = ["conversation", conversation.id];
    const current = cache.getQueryData<Conversation>(key) ?? conversation;
    if (current.title_source === "person" || current.title === named) return;
    cache.setQueryData<Conversation>(key, {
      ...current,
      title: named,
      title_source: "model",
    });
    void cache.invalidateQueries({ queryKey: ["conversations"] });
  }, [named, cache, conversation]);
  // Leaving the page puts the task's latest run in its record, so coming back opens the task at its end (WEB-U-580).
  // Not before: the open page tells a new run from a replayed one by the record it was opened with (WEB-U-414).
  const latest = useRef(transcript);
  useEffect(() => {
    latest.current = transcript;
  }, [transcript]);
  useEffect(
    () => () => {
      const key = ["conversation", conversation.id];
      // A task that is gone took this page away: written now, its old record would bring it back (WEB-U-622).
      if (cache.getQueryState(key)?.status === "success")
        cache.setQueryData<Conversation>(
          key,
          (record) =>
            record &&
            recordedRun(
              record,
              counted(latest.current, record.left_out ?? NO_PARTS),
            ),
        );
    },
    [cache, conversation.id],
  );
  // The name is live only, never replayed: coming back from a dropped stream, the task is read again.
  const was = useRef(connection);
  useEffect(() => {
    if (was.current === "reconnecting" && connection === "live") {
      // A read that fails leaves the page as it was; the next return reads again (WEB-U-670).
      cache
        .fetchQuery({
          queryKey: ["conversation", conversation.id],
          queryFn: ({ signal }) => api.conversation(conversation.id, signal),
        })
        .catch(() => undefined);
      // Notices sent while the stream was down are stored only: read them again.
      void cache.invalidateQueries({
        queryKey: ["key-uses", conversation.id],
      });
      void cache.invalidateQueries({
        queryKey: ["egress-refusals", conversation.id],
      });
    }
    was.current = connection;
  }, [connection, cache, conversation.id]);
  const readAgain = useCallback(
    () =>
      void cache.invalidateQueries({
        queryKey: ["conversation", conversation.id],
      }),
    [cache, conversation.id],
  );
  // A run ends as cancelled too when its person lost the workspace: the task's own read says so (GW-I-461).
  const runWas = useRef(transcript.run.status);
  useEffect(() => {
    if (runWas.current === "running" && transcript.run.status === "cancelled")
      readAgain();
    runWas.current = transcript.run.status;
  }, [transcript.run.status, readAgain]);
  const templates = useTemplates();
  const [switching, setSwitching] = useState(false);
  const session = useSession().data;
  const admin = session?.role === "admin";
  const desktopSwitch = useMemo<DesktopSwitch>(
    () => ({ conversation }),
    [conversation],
  );
  // GW-I-129: a message sent while the agent works is held by the gateway until the run ends.
  const slotWait = ["queued", "creating"].includes(now.sandbox);
  // Which of them stand at the end goes by how the task stands now, as the header does: while a long history loads, the
  // transcript has no environment yet, and one that starts meanwhile would be missed (WEB-U-878).
  const stands = useMemo(
    () =>
      opening
        ? {
            ...transcript,
            sandbox: opening.sandbox,
            recovery: opening.recovery,
            run: opening.run,
          }
        : transcript,
    [transcript, opening],
  );
  const held = useHeldMessages(conversation.id, stands, connection === "live");
  const actions = useActions(
    conversation.id,
    transcript,
    initialMessage,
    (message) => {
      if (session)
        listHeld(cache, conversation.id, {
          ...message,
          author: { id: session.id, email: session.email },
        });
    },
    opening,
    held.unreadable,
    held,
    admin,
  );
  // The task's model was deleted: the models are read again, and the task, whose profile no longer holds it to that one.
  const modelGone =
    actions.refused instanceof ApiError &&
    actions.refused.code === "model_gone";
  useEffect(() => {
    if (!modelGone) return;
    readAgain();
    void cache.invalidateQueries({ queryKey: ["models"] });
  }, [modelGone, readAgain, cache]);
  const attachments = useAttachments(
    conversation.id,
    undefined,
    session?.limits.upload_bytes,
  );
  // An answer to a team's lead on its way; it goes by the team's own route.
  const [answering, setAnswering] = useState<string | null>(null);
  // The text that came back to the box by itself, until the person writes or it is found on a card (WEB-U-637).
  const givenBack = useRef<string | null>(null);
  const filesLost = useUnsent({
    name: `task:${conversation.id}`,
    account: session?.id,
    text: actions.draft,
    setText: (text) => {
      givenBack.current = text;
      actions.setDraft(text);
    },
    sending: actions.sending ? (actions.prompt?.text ?? "") : answering,
    files: attachments.items.length > 0,
  });
  const changedFiles = useChangedFiles(conversation.id, transcript);
  const readChanges = useReadChanges(conversation.id);
  const layout = useRef<HTMLDivElement>(null);
  const docks = useTaskLayout(layout);
  const panel = useFilesPanel(docks);
  // A desktop task (ADR-0039 §5): its environment declares a desktop, so the panel offers its owner the Screen tab.
  const environment = templates.choices.find(
    (choice) => choice.id === conversation.template,
  );
  const desktop = screenOffered(environment, conversation, session?.id ?? null);
  // Read again on each watcher notice and sandbox change (ADR-0042), so the header's count is the sandbox's own.
  const watchers = useWatchers(
    conversation.id,
    `${transcript.watcherEvents}:${transcript.sandbox}`,
    transcript.watcherEvents > 0,
  );
  // The task's "keep the sign-in" switch (ADR-0039 §6, amended for 18.0), offered on a desktop task's Screen tab.
  const keepSignIn = useKeepSignIn(conversation, watchers.length > 0);
  // WEB-U-422: the Desktop tool's step words load as a Desktop task's page opens (its environment says so, whoever
  // views it), or at the first computer step; until then a Desktop task's desktop steps have a line without words, so
  // none shows a stand-in label. Only they wait: the answer is a step's text too (WEB-U-754).
  const desktopTask = environment?.capabilities.includes("desktop") ?? false;
  // Ready or failed gives those lines their words (failed the general label, WEB-U-422).
  const words = useSyncExternalStore(
    onDesktopWords,
    desktopWordsState,
    () => "waiting",
  );
  const wordsWanted = desktopTask || actedOnDesktop(transcript);
  useEffect(() => {
    if (wordsWanted) void loadDesktopWords();
  }, [wordsWanted]);
  const wordsWait = desktopTask && words === "waiting";
  // A new object when the words change: the transcript is memoised, and its labels are read as it renders.
  const shown = useMemo(() => ({ ...placed, words }), [placed, words]);
  // A desktop task's screen notices join the team's lines, in time order (ADR-0039 §6), from a lazily loaded layer:
  // no other task loads its code or its words (WEB-U-749).
  const [screenOutputs, setScreenOutputs] = useState(UNREAD_SCREEN);
  const hasScreen =
    desktop ||
    conversation.screen_notices === true ||
    transcript.screenNotices.length > 0;
  const screen = hasScreen ? screenOutputs : NO_SCREEN;
  const screenLines = screen.lines;
  const me = session?.id ?? null;
  // ADR-0034 S6: a lead's strip and log, or a helper's place, from a lazily loaded layer; nothing of it, not even its
  // code, while teams are off or the task is in no team (WEB-U-228, WEB-U-014).
  const [teamBar, setTeamBar] = useState<HTMLElement | null>(null);
  const [choicesRow, setChoicesRow] = useState<HTMLElement | null>(null);
  const inTeam =
    (session?.features.agent_teams ?? false) && conversation.team !== null;
  // How the last run ended, from the stored status until the stream replays: a lead's page opened after its turns
  // ended gets the team's words in its first moments, never Done (WEB-U-405, E2E-AGENTS-032 on 16r).
  // A run the record says ended reads so while the stream replays it, never Working (WEB-U-414).
  const storedAt = conversation.last_activity_at;
  const ended = runEnded(now, conversation.run_status, storedAt);
  const working = isWorking(now, conversation.run_status, storedAt);
  const team = useTeamSlot({
    conversation,
    teamsOn: session?.features.agent_teams ?? false,
    live: transcript.team,
    connection,
    viewer: me,
    bar: teamBar,
    // The lead's own run stopped (its composer's Stop): its strip says if helpers still work (GW-I-250).
    leadStopped: ended === "cancelled",
    // Its last run completed and none works: a message to a lead then starts its next turn (WEB-U-402).
    runOver: ended === "completed" && !working,
    // Its last run's ok start_member: a sign of its team before the team's first frame (WEB-U-416).
    startedTeam: startedTeam(transcript),
    // Waiting for the workspace: a helper then names the task using the lead's files (WEB-U-419).
    filesWait: now.queue?.reason === "workspace",
  });
  const teamLines = team.outputs.lines;
  // Another task's watchers keep the workspace until they are stopped (WEB-U-776), a lead's too. Otherwise a wait for it
  // in a team is a turn on the lead's files, in the team's words (WEB-U-410).
  const watchedWait = useWorkspaceWatched(
    conversation.workspace_id,
    now.queue?.reason === "workspace",
  );
  const workspaceWait =
    watchedWait ?? (inTeam ? team.outputs.workspaceWait : undefined);
  const lines = useMemo(
    () =>
      screenLines.length === 0
        ? teamLines
        : [...(teamLines ?? []), ...screenLines].sort((a, b) =>
            a.at.localeCompare(b.at),
          ),
    [teamLines, screenLines],
  );
  const canCancel = (message: QueuedMessage) =>
    me !== null && (message.author.id === me || conversation.owner_id === me);
  // GW-I-173 (WEB-U-167): a message waiting for a slot or its sandbox shows from the gateway's list, with Cancel, so a
  // reload or another tab can take it back; once it went out, the transcript has it. A team's wake, or a member's
  // first turn, shows as the gateway's notice instead, with no Cancel (WEB-U-387, WEB-U-388).
  const { waiting } = held;
  // This tab's own message, once the gateway's list has it, stands there and not here too, whatever its environment does
  // meanwhile (WEB-U-833): by its number. While the send still waits for that, one of theirs with the same words that the
  // page hadn't seen in the list at the press: another tab's message is another one, and so is an earlier one with the
  // same words (WEB-U-835).
  const [listedBefore, setListedBefore] = useState<ReadonlySet<string> | null>(
    null,
  );
  const ownMessage = actions.prompt?.failure ? undefined : actions.prompt;
  const ownListed =
    !!ownMessage &&
    [...waiting, ...held.held].some(({ id, author, text }) =>
      ownMessage.message === null
        ? author.id === me && text === ownMessage.text && !listedBefore?.has(id)
        : id === ownMessage.message,
    );
  // Failed, it keeps its place in the list's words until the list says so too.
  const ownStands =
    actions.prompt?.message != null &&
    waiting.some(({ id }) => id === actions.prompt?.message);
  // A message whose environment didn't start stands on its card, as the gateway lists it, and nowhere else: not in the
  // bar, not as this tab's own message, not in the box (WEB-U-637). While it is sent again, this tab's message is its
  // place.
  const [resent, setResent] = useState<string | null>(null);
  // The last message went from the bar over the box, and the banner the page showed at that press. Refused, the bar
  // keeps the message and the page says why, over that banner; a newer banner is newer news and wins (WEB-U-658).
  const [barPress, setBarPress] = useState<{
    banner: typeof transcript.banner;
  } | null>(null);
  // State, not a ref: the render reads it (WEB-U-644). Set only in the two ways of sending, before their first await,
  // so it lands with the new message in one render.
  const [sentBefore, setSentBefore] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const unsentCards = onCards(held.dropped, transcript);
  const cards = unsentCards.filter((message) => message.id !== resent);
  const listed = (text: string | undefined) =>
    cards.some(
      (message) =>
        message.author.id === me &&
        message.text === text &&
        !sentBefore.has(message.id),
    );
  // Known in the render, so the card and this tab's own message never stand together, not even for a frame
  // (WEB-U-644); the effect then takes the message away.
  const promptListed = listed(actions.prompt?.text);
  useEffect(() => {
    const { prompt, draft } = actions;
    if (promptListed) {
      if (draft === prompt?.text) actions.setDraft("");
      actions.withdraw();
    } else if (givenBack.current !== null && draft) {
      if (draft !== givenBack.current) givenBack.current = null;
      else if (listed(draft)) actions.setDraft("");
    }
  });
  /** Cancels a message nobody has yet; the person's own words and files go back to a box that is empty (WEB-U-895). */
  const takeBack = async (message: QueuedMessage) => {
    if ((await held.remove(message.id)) !== "removed") return;
    // As the box is once the gateway has answered: what was written meanwhile stays.
    const { actions: box, attachments: files } = here.current;
    if (message.author.id !== me || box.draft || files.items.length > 0) return;
    box.setDraft(message.text);
    files.adopt(message.attachments);
  };
  const sendAgain = async (message: QueuedMessage) => {
    if (actions.sending || resent) return;
    setBarPress(null);
    setSentBefore(new Set(unsentCards.map(({ id }) => id)));
    setListedBefore(held.listed && new Set(held.listed.map(({ id }) => id)));
    setResent(message.id);
    // Sent, or kept by the gateway once more: the new message takes the place of this record.
    if (await actions.send(message.text, message.attachments, true))
      await held.remove(message.id);
    else actions.withdraw();
    setResent(null);
  };
  // A message of this tab's own that was cancelled, here or in another tab, stops waiting on screen (WEB-U-866): it left
  // the list, and no run took it. One put back after a loss is listed when it goes out too, so out of the list it was
  // cancelled; one that waited for a place was, while the task still waits. Of any other the transcript tells, once it has
  // come as far as the list. Before the page is painted, or it would show here for a moment.
  const lastListed = useRef(new Map<string, QueuedMessage["state"]>());
  const { withdraw } = actions;
  const ownId = ownMessage?.message;
  const caughtUp =
    held.list?.seq !== undefined && transcript.lastSeq >= held.list.seq;
  useLayoutEffect(() => {
    if (!held.listed) return;
    // A team's wake or a member's first turn is the gateway's, never this tab's message: its going is no cancel of the
    // person's (WEB-U-387, WEB-U-388).
    const states = new Map(
      held.listed
        .filter((item) => !gatewayTurn(item))
        .map((item) => [item.id, item.state]),
    );
    for (const [id, state] of states) lastListed.current.set(id, state);
    if (!ownId || states.has(ownId)) return;
    const was = lastListed.current.get(ownId);
    if (
      was === "held" ||
      (was === "waiting_for_slot" && slotWait) ||
      (was && caughtUp)
    )
      withdraw();
  }, [held.listed, slotWait, caughtUp, ownId, withdraw]);
  const send = async (text: string) => {
    setBarPress(null);
    resume();
    // While the lead waits for its person, the message box answers it (WEB-U-224).
    if (team.outputs.asked) {
      setAnswering(text);
      return team.actions.answer(text).finally(() => setAnswering(null));
    }
    setSentBefore(new Set(unsentCards.map(({ id }) => id)));
    setListedBefore(held.listed && new Set(held.listed.map(({ id }) => id)));
    const sent = await actions.send(text, attachments.paths);
    if (sent) attachments.clear();
    // Refused, or let through again: the task's own read says whether it can run (GW-I-461).
    if (!sent || conversation.cannot_run) readAgain();
    return sent;
  };
  const {
    ref: scrollRef,
    contentRef,
    onScroll,
    resume,
    paused,
    unseen,
  } = useFollow(transcript.lastSeq);
  // Going on from an earlier point, and bringing back (ADR-0048), for the task's own person: what the turns' part, which
  // does it, needs of this page.
  const here = useRef({ transcript, leftOut, actions, attachments });
  useEffect(() => {
    here.current = { transcript, leftOut, actions, attachments };
  });
  const own = me !== null && me === conversation.owner_id;
  const waits = slotWait || (!working && holdsBack(held.held));
  const works = working || actions.sending;
  const unanswered = now.run.status === "queued";
  const going = useMemo<Going | null>(
    () =>
      own
        ? {
            task: conversation,
            waits,
            works,
            unanswered,
            watchers,
            desktop: desktopTask,
            page: () => here.current,
          }
        : null,
    [own, conversation, waits, works, unanswered, watchers, desktopTask],
  );
  // The bar gets its divider only while content sits under it (UI-GUIDELINES §7).
  const [scrolled, setScrolled] = useState(false);
  const t = useT();
  // What the agent read, once a run read something: in the task's menu, for the few who ask (WEB-U-902).
  const read = Object.values(transcript.context).some(
    (one) => one.instructions.length + one.skills.length + one.skipped.length,
  );
  const { show } = panel;
  const { menu } = team.outputs;
  const more = useMemo(
    () =>
      read
        ? [
            {
              id: "read",
              label: t("files.read"),
              icon: BookOpen,
              onSelect: () => show("context"),
            },
            ...menu,
          ]
        : menu,
    [read, menu, show, t],
  );
  const runStarts = useMemo(
    () =>
      Object.fromEntries(
        Object.entries(transcript.runs).map(([id, run]) => [id, run.startedAt]),
      ),
    [transcript.runs],
  );
  const beginning =
    connection === "live" &&
    transcript.items.length === 0 &&
    // A lead whose team already has messages has begun, whatever its own turns (ADR-0034 S6).
    team.outputs.lines.length === 0 &&
    unsentCards.length === 0 &&
    !["queued", "creating"].includes(transcript.sandbox) &&
    waiting.length === 0 &&
    !actions.prompt;
  // "Your workspace starts empty" only when it is: a task can open on a workspace with files (a screen review
  // before 17.0).
  const empty = useWorkspaceEmpty(conversation.id, beginning);
  /** A helper's page before its first turn: what became of it (WEB-U-969). */
  const unstarted = beginning ? team.outputs.start : null;
  // The transcript's props stay the same while the person types, so a keystroke doesn't re-render it (WEB-U-151).
  const { show: showPanel } = panel;
  const { setDraft } = actions;
  const openChanges = useCallback(() => showPanel("changes"), [showPanel]);
  const followUp = useCallback(
    (text: string) => {
      setDraft(text);
      document
        .querySelector<HTMLTextAreaElement>(".composer textarea")
        ?.focus();
    },
    [setDraft],
  );
  const templateNames = useMemo(
    () =>
      Object.fromEntries(
        templates.choices.map((choice) => [choice.id, choice.label]),
      ),
    [templates.choices],
  );
  // The gateway's notices, in the queue's order beside the person's waiting message (WEB-U-420): a task waits with at
  // most one turn of its own, and the notice says only that one waits.
  const notices = slotWait && (
    <>
      {held.briefWaiting && team.outputs.briefNotice && (
        <p className="transcript-notice type-small muted">
          {team.outputs.briefNotice}
        </p>
      )}
      {held.wakeWaiting && (
        <p className="transcript-notice type-small muted">
          {t("notice.wakeTeam")}
        </p>
      )}
      {held.channelWakeWaiting && (
        <p className="transcript-notice type-small muted">
          {t("notice.wakeChannel")}
        </p>
      )}
    </>
  );
  const reasonOf = (message: QueuedMessage) =>
    failureSentence(
      actionFailure(
        startFailure(message.reason ?? "", message.cause, leftOut.length > 0),
      ),
      t,
      admin,
    );
  const newest = cards.at(-1);
  const unsentReason = newest ? reasonOf(newest) : null;
  const refusedAgain = keptUnstarted(actions.refused) ? null : actions.refused;
  // What the header and the page say of the run, from the same facts (WEB-U-638). A message that wasn't sent says why
  // there, unless a message is being sent or the task waits for its place.
  const state = {
    transcript: now,
    sending: actions.sending,
    failure:
      actions.prompt || slotWait || waiting.length > 0
        ? (actions.prompt?.failure ?? null)
        : unsentReason,
    // Its message waits for an environment that is up but hasn't taken it, or for the next one (WEB-U-820).
    awaited: waiting.length > 0,
    waitingForYou: team.outputs.asked !== null,
    leadWaiting: team.outputs.leadWaiting,
    leadGaveUp: team.outputs.leadGaveUp,
    leadCarriesOn: team.outputs.leadCarriesOn,
    teamStopped: stoppedBefore(transcript, team.outputs.stoppedByPerson),
    // Only while the page shows that it never ran: a helper stopped after it started reads its run's end.
    helperStopped: beginning && team.outputs.stoppedLine !== null,
    helperStart: unstarted,
  };
  // As refusedAgain decides it: a message kept but not started is said on its card (WEB-U-637).
  const barRefused =
    barPress &&
    // No banner is no newer news (a run's start clears it): only another banner than the press's ends the refusal.
    (transcript.banner === null || transcript.banner === barPress.banner) &&
    actions.refused &&
    !keptUnstarted(actions.refused)
      ? actions.refused
      : null;
  const stopRefused = actions.stopRefused && notStopped(actions.stopRefused, t);
  // A card says why its message wasn't sent; over the conversation stands why it couldn't be sent again.
  const refusedNow = unsentReason ? refusedAgain : barRefused;
  return (
    <div className="conversation-layout" data-panel={panel.open} ref={layout}>
      {/* Its icon buttons' tooltips stay inside the page, never under the Files panel beside it (a first-hour check
          before 17.0; WEB-U-267). */}
      <section
        className="conversation-page"
        aria-label={t("live.region")}
        data-scrolled={scrolled}
        data-tip-bounds=""
      >
        <ConversationControls
          conversation={conversation}
          {...state}
          panel={
            <>
              {desktop && (
                <ScreenToggle
                  open={panel.open && panel.tab === "screen"}
                  acting={actingOnDesktop(transcript)}
                  onOpen={() => panel.show("screen")}
                />
              )}
              <FilesToggle open={panel.open} onToggle={panel.flip} />
            </>
          }
          more={more}
          teamKnown={team.outputs.known}
          teamSeen={team.joining}
          choices={
            <TaskChoices
              conversation={conversation}
              transcript={now}
              sending={actions.sending}
              onSwitching={setSwitching}
              row={choicesRow}
            />
          }
        />
        <div className="choices-row" ref={setChoicesRow} />
        <LostBand under="header" />
        {inTeam && <div ref={setTeamBar} />}
        {team.layer}
        {hasScreen && (
          <PanelBoundary fallback={(retry) => <AskAgain retry={retry} />}>
            <Suspense fallback={null}>
              <ScreenLayer
                conversationId={conversation.id}
                desktop={desktop}
                notices={conversation.screen_notices === true}
                transcript={transcript}
                connection={connection}
                docks={docks}
                panel={panel}
                onOutputs={setScreenOutputs}
              />
            </Suspense>
          </PanelBoundary>
        )}
        {watchers.length > 0 && (
          <Suspense fallback={null}>
            <WatchersBar conversationId={conversation.id} watchers={watchers} />
          </Suspense>
        )}
        {/* The run goes on though the person asked it to stop: said before any older news (WEB-U-796). */}
        {stopRefused ? (
          <ErrorMessage error={stopRefused} />
        ) : (
          !actions.prompt?.failure &&
          (refusedNow instanceof ApiError &&
          refusedNow.code === "model_settings_invalid" ? (
            // Its card or its place in the bar says "Not sent".
            <p role="alert" className="error-message type-small">
              <RefusedModel
                again
                error={refusedNow}
                words={requestFailureMessage(refusedNow, t)}
              />
            </p>
          ) : (
            <ErrorMessage
              error={
                refusedNow
                  ? requestFailureMessage(refusedNow, t)
                  : unsentReason
                    ? null
                    : transcript.banner
                      ? noticeText(transcript.banner, t, admin)
                      : actions.error
              }
            />
          ))
        )}
        {connection === "connecting" && <Skeleton label={t("live.loading")} />}
        {connection === "reconnecting" && (
          <p className="type-small muted" role="status">
            {t("live.reconnecting")}
          </p>
        )}
        {connection === "closed" && (
          <p className="type-small">
            {t("live.closed")}
            {sentenceGap(t.locale)}
            <a href={`/c/${encodeURIComponent(conversation.id)}`}>
              {t("live.reload")}
            </a>
            .
          </p>
        )}
        <div
          className="transcript-scroll"
          role="region"
          aria-label={t("live.transcript")}
          tabIndex={0}
          ref={scrollRef}
          onScroll={() => {
            onScroll();
            setScrolled((scrollRef.current?.scrollTop ?? 0) > 0);
          }}
        >
          <div ref={contentRef} className="transcript-column">
            {beginning && (
              <p className="conversation-empty muted">
                {team.outputs.stoppedLine ??
                  unstarted?.line ??
                  t(empty === true ? "live.empty" : "live.begin")}
              </p>
            )}
            <PanelBoundary>
              <DesktopSwitchContext.Provider value={desktopSwitch}>
                <TranscriptView
                  transcript={shown}
                  wordsWait={wordsWait}
                  conversationId={conversation.id}
                  viewer={me}
                  changedFiles={changedFiles}
                  onOpenChanges={openChanges}
                  onReadChanges={readChanges}
                  onOpenFile={panel.showFile}
                  onFollowUp={followUp}
                  templateNames={templateNames}
                  admin={admin}
                  lines={lines}
                  leftOut={leftOut}
                  going={going}
                  watching={now.run.status === "failed" ? watchers.length : 0}
                  failedNext={carriesOnNext(
                    team.outputs.leadCarriesOn,
                    composerReason(
                      now.run,
                      now.sandbox,
                      false,
                      t,
                      now.queue,
                      workspaceWait,
                    ) !== null,
                  )}
                />
              </DesktopSwitchContext.Provider>
              {waiting.map((message, index) => (
                <Fragment key={message.id}>
                  {index === held.gatewayAt && notices}
                  <OptimisticMessage
                    text={message.text}
                    status={now.sandbox === "queued" ? "queued" : "starting"}
                    // The gateway's rule (GW-I-595): until somebody has it, also while its environment starts.
                    {...(slotWait &&
                    message.state !== "sent" &&
                    canCancel(message)
                      ? { onCancel: () => void takeBack(message) }
                      : {})}
                    onGone={arrival.request}
                  />
                </Fragment>
              ))}
              {held.gatewayAt >= waiting.length && notices}
              {cards.map((message) => (
                <OptimisticMessage
                  key={message.id}
                  text={message.text}
                  files={message.attachments}
                  failed
                  message={reasonOf(message)}
                  cause={admin ? message.cause : null}
                  // Sent again, a task over its limit can only fail again (WEB-U-817).
                  onRetry={
                    message.cause === "history"
                      ? undefined
                      : () => void sendAgain(message)
                  }
                  onDismiss={
                    canCancel(message)
                      ? () => void held.remove(message.id)
                      : undefined
                  }
                  onGone={arrival.request}
                />
              ))}
              {actions.prompt && !promptListed && !ownListed && !ownStands && (
                <OptimisticMessage
                  text={actions.prompt.text}
                  status={actions.prompt.status}
                  failed={Boolean(actions.prompt.failure)}
                  inBox={actions.draft === actions.prompt.text}
                  message={actions.prompt.failure ?? undefined}
                  error={actions.refused}
                  onRetry={() => {
                    if (!actions.prompt) return;
                    const { text, again: apart } = actions.prompt;
                    void (apart ? actions.send(text, [], true) : send(text));
                  }}
                  onGone={arrival.request}
                />
              )}
            </PanelBoundary>
          </div>
        </div>
        {/* No scrollbar at rest, and none of its width: a thin one over the edge while it scrolls (WEB-U-485). */}
        <OverlayScrollbar target={scrollRef} />
        {paused && (
          <FollowControl
            unseen={unseen}
            onResume={() => {
              resume("reader");
              // The button goes once the view is at the end: the transcript, now showing the latest, keeps the focus
              // instead of the page (WEB-U-274).
              scrollRef.current?.focus({ preventScroll: true });
            }}
          />
        )}
        {team.outputs.answerProblem && (
          <p
            className="type-small composer-reason"
            data-tone="danger"
            role="alert"
          >
            {team.outputs.answerProblem}
          </p>
        )}
        <RunSentence
          {...state}
          stored={conversation.run_status}
          storedAt={storedAt}
          team={
            conversation.team?.state === "running"
              ? conversation.team.role
              : null
          }
        />
        <CannotRun code={conversation.cannot_run} />
        <PanelBoundary>
          <Composer
            focusOnArrival={arrival.arrived}
            onArrived={arrival.used}
            run={now.run}
            ended={!working && now.run.status === "running"}
            sandbox={now.sandbox}
            queue={now.queue}
            workspaceWait={workspaceWait}
            sending={actions.sending}
            cancelling={actions.cancelling}
            disabledReason={
              switching
                ? t("live.changingEnvironment")
                : (unstarted?.locked ?? null)
            }
            value={actions.draft}
            onChange={actions.setDraft}
            attachments={attachments}
            route={conversation.model_route}
            filesLost={cards.length > 0 ? null : filesLost}
            filesAlone={!team.outputs.asked}
            held={{
              held: held.held,
              dropped: held.dropped.filter(
                (message) => !unsentCards.includes(message),
              ),
              me,
              canCancel,
              notice: held.notice ? t(held.notice) : null,
              untilHandBack: screen.takenOver,
              line: team.outputs.heldLine,
              lines: held.lines && {
                ...held.lines,
                task: conversation.id,
                watching: watchers.length > 0,
                mine: own,
              },
              nextTry: held.nextTry,
              startsAgain: held.startsAgain,
              onCancel: held.remove,
              onSendNow: actions.sendNow,
              // How the page saw that run end: "Stopped" only for a run really stopped (WEB-U-648).
              runEnd: (run) => transcript.runs[run]?.status,
              // An edit of a waiting message goes once its first version is removed (design note waiting-messages).
              onReplace: held.remove,
              // A dropped message goes again as a new message; the dropped one then leaves the list. It isn't the box's:
              // what its person writes there stays, and refused it stays in the bar, the reason said once (WEB-U-658).
              onSendAgain: (message) => {
                setBarPress({ banner: transcript.banner });
                void actions
                  .send(message.text, message.attachments, true)
                  .then((sent) => {
                    if (sent) return held.remove(message.id);
                    actions.withdraw();
                  });
              },
            }}
            onSend={send}
            onStop={actions.stop}
            stopHint={team.outputs.stopHint}
            notice={team.outputs.composerNotice}
          />
        </PanelBoundary>
      </section>
      {panel.open && (
        <PanelBoundary>
          <LazyFilesPanel
            docks={docks}
            conversationId={conversation.id}
            restored={panel.restored}
            target={panel.target}
            running={now.run.status === "running"}
            version={`${now.run.id ?? ""}:${now.run.status}`}
            tab={panel.tab}
            desktop={desktop}
            transcript={transcript}
            runStarts={runStarts}
            screenNotices={transcript.screenNotices}
            signInMayRemain={screen.signInMayRemain}
            keepSignIn={desktop ? keepSignIn : null}
            screenHandedBack={screen.handedBack}
            onTab={panel.setTab}
            onClose={panel.close}
          />
        </PanelBoundary>
      )}
    </div>
  );
}
