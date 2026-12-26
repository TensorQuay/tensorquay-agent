"use client";

import {
  Clock,
  KeyRound,
  LogOut,
  Maximize2,
  MessageSquare,
  X,
} from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";

import { useSplit, type SplitMode } from "../files/split-context";
import { useT } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/translate";
import type { ScreenNoticeView } from "../transcript/types";
import { ActionMenu } from "../ui/ActionMenu";
import { Button } from "../ui/Button";
import { Icon } from "../ui/Icon";
import { leaveForSignIn } from "../unsent/boxes";

import { screenNoticeWords } from "./notices";
import { Replay } from "./Replay";
import { stepPicture, type ReplayStep } from "./replay-steps";
import type { ScreenState } from "./screen-state";
import { SignOutDialog } from "./SignOut";
import type { KeepSignIn } from "./use-keep-sign-in";
import { useScreen } from "./use-screen";
import "./catalogue";

/**
 * Lets go of the pointer a press on the picture took (WEB-U-336). noVNC captures it on the picture's mousedown: a layer
 * over the whole page (`noVNC_mouse_capture_elem`, z-index 10000 in the body), hidden by a mouseup that reaches it or the
 * window (core/util/events.js). When the mouseup lands on the canvas, whose handler stops it, the layer would stay over
 * the page and take the next click: found in the expanded screen while it was a dialog, and still done whenever the
 * expanded screen goes back to the panel. A mouseup on the layer is noVNC's own release: it passes the button's release to the canvas, then lets go. The
 * package exports nothing but RFB, so this goes by the layer's id; with no capture held it does nothing.
 */
function releasePointer() {
  const held = (document as Document & { captureElement?: Element | null })
    .captureElement;
  if (held)
    document
      .getElementById("noVNC_mouse_capture_elem")
      ?.dispatchEvent(new MouseEvent("mouseup"));
}

/**
 * The picture as last seen, kept behind the screen client that begins anew on the same socket (WEB-U-725): the old client
 * takes its canvas with it, and the new one draws its first frame about a second later. A client replaced before it drew
 * (its canvas still clear) leaves the picture there was.
 */
function lastPicture(target: HTMLElement): string {
  const canvas = target.querySelector("canvas");
  const middle =
    canvas?.width && canvas.height
      ? canvas
          .getContext("2d")
          ?.getImageData(canvas.width >> 1, canvas.height >> 1, 1, 1)
      : undefined;
  return canvas && middle?.data[3]
    ? `url("${canvas.toDataURL()}")`
    : target.style.backgroundImage;
}

/** The panel's status line for each state (the design note §2), in the reader's words. */
const STATUS: Readonly<Record<ScreenState["kind"], MessageKey>> = {
  connecting: "screen.connecting",
  watching: "screen.watching",
  taking: "screen.watching",
  control: "screen.control",
  other: "screen.otherTab",
  notRunning: "screen.notRunning",
  tooMany: "screen.tooMany",
  unavailable: "screen.unavailable",
  reconnecting: "screen.reconnecting",
  signedOut: "screen.signInEnded",
  cantOpen: "screen.cantOpen",
};

/** Why the screen can't be opened, in words: a deleted task or a wrong link isn't a matter of who owns it. */
const CANT_OPEN: Readonly<
  Record<Extract<ScreenState, { kind: "cantOpen" }>["why"], MessageKey>
> = {
  noDesktop: "screen.noDesktop",
  notOwner: "screen.cantOpen",
  notFound: "screen.notFound",
};

/** States that show the live picture (dimmed while it is away). */
const LIVE = new Set<ScreenState["kind"]>([
  "watching",
  "taking",
  "control",
  "other",
  "unavailable",
  "reconnecting",
]);

/** Two presses of Escape within this long hand the keyboard back to the page (the design note §6). */
const RELEASE_MS = 1_000;

/** Away (connecting again, the screen unavailable) this long, the status says the agent's work isn't affected. */
export const LONG_AWAY_MS = 120_000;
const AWAY = new Set<ScreenState["kind"]>([
  "connecting",
  "unavailable",
  "reconnecting",
]);

/**
 * The status line's words: the state's own, told apart where the person needs the next step (ADR-0039 §6). A Take over
 * waits while the gateway stops the run and resets the browser (its end clears it), so control means a sign-in lasts;
 * control granted before that finished says a sign-in may not last. After a hand-back, that a message lets the agent
 * carry on; a Take over that got no answer, to try again; the screen away for long, that the agent's work isn't
 * affected. Watching with Replay shown, that the panel shows past steps and Live the desktop now (WEB-U-366).
 */
export function statusKey(
  state: ScreenState,
  working: boolean,
  handedBack: boolean,
  longAway: boolean,
  replaying = false,
): MessageKey {
  switch (state.kind) {
    case "taking":
      return "screen.takingStopping";
    case "control":
      if (state.screenAway) return "screen.controlScreenAway";
      return state.ready ? "screen.control" : "screen.controlNotReady";
    case "watching":
      if (state.takeOverFailed) return "screen.takeOverFailed";
      if (replaying)
        return working ? "screen.replayingWorking" : "screen.replayingIdle";
      if (working) return "screen.watching";
      return handedBack ? "screen.handedBackIdle" : "screen.watchingIdle";
    case "other":
      return state.screenAway ? "screen.otherTabScreenAway" : "screen.otherTab";
    case "unavailable":
      return longAway ? "screen.unavailableLong" : "screen.unavailable";
    case "cantOpen":
      return CANT_OPEN[state.why];
    case "notRunning":
      return state.stopping ? "screen.stopping" : "screen.notRunning";
    default:
      return STATUS[state.kind];
  }
}

/**
 * A task's desktop, live (ADR-0039 §5 and §6; WEB-U-242): the picture, its state in words, and Take over or Hand back.
 * View-only is the gateway's rule; the screen client is set view-only as well, as a courtesy. The client (noVNC,
 * MPL-2.0, unmodified) loads with the panel, never with the task page.
 */
export function ScreenPanel({
  conversationId,
  working,
  steps = [],
  runStarts = {},
  notices = [],
  signInMayRemain = true,
  handedBack: handedBackHere = false,
  keepSignIn = null,
}: {
  conversationId: string;
  /** Whether the agent's run is active, for the status line. */
  working: boolean;
  /** The task's desktop actions, for the replay (WEB-U-247). */
  steps?: readonly ReplayStep[];
  /** When each run started, for the replay's run picker. */
  runStarts?: Readonly<Record<string, string>>;
  /** The task's live screen notices: a sign-out's outcome arrives as one (WEB-U-259). */
  notices?: readonly ScreenNoticeView[];
  /**
   * Whether the browser may hold a sign-in (ADR-0039 §6: anything used it since its last clear); true when unknown. When
   * it can't, clearing is shown unavailable and says why, so it never reports clearing what was already clear.
   */
  signInMayRemain?: boolean;
  /**
   * The page knows from the notices that the person handed back and nothing has run since (`waitsAfterHandBack`), so
   * the status keeps its next step after a reload, as it does after a hand-back in this panel.
   */
  handedBack?: boolean;
  /**
   * The task's "keep the sign-in" switch (ADR-0039 §6, amended for 18.0; WEB-U-475): a check item in the ⋯, offered
   * whether or not the screen is live, since it is the task's setting; null when the task has no desktop.
   */
  keepSignIn?: KeepSignIn | null;
}) {
  const t = useT();
  const screen = useScreen(conversationId, true, undefined, working);
  // The picture is one element the screen client draws into, made here rather than by React, so it stays the same
  // element, and the same connection, across Expand and back (the design note §1: one live view at a time).
  const pictureRef = useRef<HTMLDivElement | null>(null);
  /** The picture's element, made once, on first use in an effect. */
  const picture = () => (pictureRef.current ??= document.createElement("div"));
  const [slot, setSlot] = useState<HTMLDivElement | null>(null);
  // Expand opens the screen as files open (WEB-U-494, WEB-U-565): a split beside the chat, then the full width, the
  // panel made wider and never a dialog over the page.
  const split = useSplit();
  const expanded = split.mode !== "panel";
  const client = useRef<import("@novnc/novnc").default | null>(null);
  const { state, channel } = screen;
  const control = state.kind === "control";
  // The channel the screen client finished connecting on (its `connect`), so a new channel starts unconnected. Typing is
  // offered only once this tab holds the screen and the client takes input: a grant that came before the client had
  // loaded, or while it reconnects, once left the picture view-only under "You have control" (c16, 12 Oct 2026).
  const [connectedOn, setConnectedOn] = useState<typeof channel>(null);
  const typing = control && channel !== null && connectedOn === channel;
  // A picture is being drawn: the screen client is connected on the open channel, or about to be, with the last picture
  // still shown, on a screen that came back.
  const drawn =
    channel !== null && (connectedOn === channel || channel.follows);
  const [signingOut, setSigningOut] = useState(false);
  // After the person hands back here, nothing runs until a message is sent (ADR-0039 §6): the status says so until a
  // run starts. Not after a restart took control away: the person didn't hand back, and the transcript says why.
  const [handedBack, setHandedBack] = useState(false);
  // The sign-out asked for here: its outcome is the first sign-out notice after this count.
  const [asked, setAsked] = useState<number | null>(null);
  const [wasWorking, setWasWorking] = useState(working);
  if (wasWorking !== working) {
    setWasWorking(working);
    if (working) {
      setHandedBack(false);
      // The sign-out's outcome is the transcript's to keep; under the panel it goes once a run starts (#16).
      setAsked(null);
    }
  }
  // The screen away for long: it retries by itself, and the agent reads the screen inside the sandbox, not this
  // picture, so its work goes on (no message would help: a new run restarts nothing of the screen).
  const away = AWAY.has(state.kind);
  const [longAway, setLongAway] = useState(false);
  if (!away && longAway) setLongAway(false);
  useEffect(() => {
    if (!away) return;
    const timer = setTimeout(() => setLongAway(true), LONG_AWAY_MS);
    return () => clearTimeout(timer);
  }, [away]);
  // Live or Replay: the replay once the desktop isn't running; while it is, the person may switch to it.
  const [mode, setMode] = useState<"live" | "replay">("live");
  const pictured = steps.some((step) => stepPicture(step) !== undefined);
  const replaying =
    state.kind === "notRunning" || (mode === "replay" && pictured);
  // A sign-out is accepted with no answer (202); its outcome is the first sign-out notice after it was asked for. The
  // count is taken when the dialog opens, before the request, so an outcome faster than the 202 still counts.
  const outcomes = notices.filter(
    (notice) =>
      notice.kind === "screen.signed_out" ||
      notice.kind === "screen.sign_out_failed",
  );
  const [before, setBefore] = useState(0);
  const outcome = asked === null ? undefined : outcomes[asked];
  // The run's reset couldn't empty the browser (`reset_ok: false`): earlier sign-ins may be there until a clear in this
  // control succeeds. No new grant comes after it, so the panel counts the outcomes there were at the grant, and a
  // sign-out that worked since then lifts the warning (an earlier one never does).
  const [grant, setGrant] = useState<{ control: boolean; at: number }>({
    control,
    at: outcomes.length,
  });
  if (grant.control !== control) setGrant({ control, at: outcomes.length });
  const cleared = outcomes
    .slice(grant.at)
    .some((notice) => notice.kind === "screen.signed_out");
  const unclean = state.kind === "control" && !state.resetOk && !cleared;

  // The picture goes where it is shown: the panel's slot, the same one when expanded.
  useEffect(() => {
    slot?.appendChild(picture());
  }, [slot]);

  // On a screen that came back under the same control (WEB-U-725): whether the desktop had the keyboard as its client was
  // replaced. Null for a Take over, which always gives it.
  const hadKeys = useRef<boolean | null>(null);
  /** Whether this tab had the desktop's input as of the last render. */
  const held = useRef(false);
  // The screen client attaches to each open channel, and leaves with it.
  useEffect(() => {
    const target = picture();
    if (!channel) return;
    let gone = false;
    void import("@novnc/novnc").then(({ default: RFB }) => {
      if (gone) return;
      const rfb = new RFB(target, channel, { shared: true });
      // Until the desktop's first frame (about a second: the VNC server's first poll) the client paints its own dark
      // backdrop; the panel's surface shows instead, as the desktop's bare root is white by design (WEB-U-477).
      rfb.background = "transparent";
      rfb.scaleViewport = true;
      rfb.resizeSession = false;
      rfb.clipViewport = false;
      rfb.viewOnly = true;
      rfb.addEventListener("connect", () => {
        if (!gone) setConnectedOn(channel);
      });
      rfb.addEventListener("disconnect", () => {
        if (!gone) setConnectedOn(null);
      });
      client.current = rfb;
    });
    return () => {
      gone = true;
      releasePointer();
      target.style.backgroundImage = channel.replaced
        ? lastPicture(target)
        : "";
      // One replaced again before it connected never had it: what the client before it left stands.
      if (!channel.replaced) hadKeys.current = null;
      else if (held.current)
        hadKeys.current = target.contains(document.activeElement);
      client.current?.disconnect();
      client.current = null;
    };
  }, [channel]);

  // Input passes only while this tab holds the screen and its client is connected.
  useEffect(() => {
    if (client.current) client.current.viewOnly = !typing;
  }, [typing]);

  // The keyboard follows control (WEB-U-270): the desktop takes it once this tab holds the screen and its client takes
  // input, and Take over takes it back after the hand-back, when it was in the panel; the button pressed is gone either
  // way.
  const section = useRef<HTMLElement>(null);
  const takeOverButton = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const had = held.current;
    held.current = typing;
    const active = document.activeElement;
    const inPanel =
      active === null ||
      active === document.body ||
      (section.current?.contains(active) ?? false);
    if (typing) {
      // A screen that came back gives the keyboard only where it was, and only while nothing else took it: the person may
      // have left the desktop, be writing a message by now, or stand on Hand back.
      const free =
        active === null ||
        active === document.body ||
        picture().contains(active);
      if (hadKeys.current === null || (hadKeys.current && free))
        client.current?.focus();
      hadKeys.current = null;
      return;
    }
    if (!control) hadKeys.current = null;
    if (had && inPanel) takeOverButton.current?.focus();
  }, [typing, control]);

  // Escape twice releases the keyboard to the page; once still reaches the desktop.
  useEffect(() => {
    const target = picture();
    if (!typing) return;
    // No Escape yet: never 0, which in the page's first second made a single Escape the second of two (WEB-U-544).
    let last = Number.NEGATIVE_INFINITY;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      const now = performance.now();
      // Given back from the expanded screen, the keyboard lands on the panel, not on the page's body: the next
      // Escape is then the panel's (the split steps back), as it was the expanded dialog's (WEB-U-565). In the docked
      // panel it lands nowhere, as before: a third Escape there would close the panel and hand the desktop back.
      if (now - last < RELEASE_MS) {
        client.current?.blur();
        if (expanded) section.current?.focus();
      }
      last = now;
    };
    target.addEventListener("keydown", onKey, true);
    return () => target.removeEventListener("keydown", onKey, true);
  }, [typing, expanded]);

  // The picture's own attributes follow the state, as React would set them on an element of its own.
  const dimmed = state.kind === "reconnecting" || state.kind === "unavailable";
  const label = t(typing ? "screen.pictureControl" : "screen.picture");
  const helpId = useId();
  const waitId = useId();
  useEffect(() => {
    const element = picture();
    element.className = "screen-picture";
    // In control the picture takes the keys: an application, so a screen reader passes them through, described by the
    // help that says how to leave it (Escape twice); watching, an image (the c16 a11y pass).
    element.setAttribute("role", typing ? "application" : "img");
    if (typing) element.setAttribute("aria-describedby", helpId);
    else element.removeAttribute("aria-describedby");
    element.setAttribute("aria-label", label);
    element.toggleAttribute("data-live", LIVE.has(state.kind));
    element.toggleAttribute("data-away", dimmed);
    element.toggleAttribute("data-control", typing);
    // No picture is drawn until the screen client connects, and none once it drops (it takes its canvas with it): no
    // empty box then (a pass over the pages before 17.0); the slot keeps its room and says that it is coming (WEB-U-334).
    element.toggleAttribute("data-empty", !drawn);
  }, [label, state.kind, dimmed, typing, helpId, drawn]);

  // The screen stopped being live while expanded (the desktop stopped, a refusal): it goes back to the panel.
  const live = LIVE.has(state.kind);
  // The picture's room is kept from the moment Take over is offered: a button that dropped by the picture's height as it
  // came lost the press under way (WEB-U-334, WEB-E2E-234). Not once the screen is away for long: nothing is coming.
  const roomed = live && !longAway;
  const closeSplit = split.close;
  useEffect(() => {
    if (expanded && !live) closeSplit();
  }, [expanded, live, closeSplit]);
  // Focus follows each move, as a file's does: into the split, its name; between the split and the full width, the
  // same button; back to the panel, Expand, or the panel itself when Expand has gone with the picture (WEB-U-270). A
  // press on the picture lets go of the pointer then (WEB-U-336).
  const heading = useRef<HTMLHeadingElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  const expand = useRef<HTMLButtonElement>(null);
  const modeBefore = useRef<SplitMode>(split.mode);
  const [chat, setChat] = useState("");
  useEffect(() => {
    const from = modeBefore.current;
    modeBefore.current = split.mode;
    if (from === split.mode) return;
    if (from === "panel") heading.current?.focus();
    else if (split.mode === "panel") {
      releasePointer();
      (expand.current ?? section.current)?.focus();
    } else toggle.current?.focus();
    setChat(
      split.mode === "full"
        ? t("files.chatHidden")
        : from === "full"
          ? t("files.chatBack")
          : "",
    );
  }, [split.mode, t]);
  // Granted, the status says so only once the client takes the keys; until then it is still connecting, or still
  // reconnecting on a screen that came back.
  const status =
    control && !typing
      ? channel?.follows
        ? "screen.controlScreenAway"
        : "screen.connecting"
      : statusKey(
          state,
          working,
          handedBack || handedBackHere,
          longAway,
          replaying,
        );
  // Clearing, from the menu or from the warning that asks for it: the count is taken before the request.
  const clear = () => {
    setBefore(outcomes.length);
    setSigningOut(true);
  };
  // A clear's answer: under the warning's button while the warning shows, else at the panel's end.
  const result = asked !== null && (
    <p
      className="type-small muted"
      role="status"
      data-tone={
        outcome?.kind === "screen.sign_out_failed" ? "danger" : undefined
      }
    >
      {outcome ? screenNoticeWords(outcome, t) : t("screen.signingOutBrowser")}
    </p>
  );
  // The status line, and what goes under the picture: one set, the same in the panel and expanded (the size a person
  // signs in at; a UX review before 17.0). Control granted
  // while the agent may still be stopping: a state to wait out, in the attention tone with a clock, until the line
  // changes as it says (a pass over the pages before 17.0; WEB-U-333).
  const late = status === "screen.controlNotReady";
  const statusLine = (
    <p
      className="type-small screen-status"
      role="status"
      aria-live="polite"
      data-tone={late ? "warn" : undefined}
    >
      {late && <Icon glyph={Clock} size={16} />}
      {t(status)}
    </p>
  );
  // Take over, Hand back or Sign in, first in the row.
  const holdButtons = (
    <>
      {(state.kind === "watching" || state.kind === "taking") && (
        <Button
          ref={takeOverButton}
          variant="secondary"
          loading={state.kind === "taking"}
          onClick={() => {
            // A new Take over: an earlier sign-out's outcome no longer describes this browser (#16).
            setAsked(null);
            screen.takeOver();
          }}
        >
          {t("screen.takeOver")}
        </Button>
      )}
      {control && (
        <Button
          variant="primary"
          onClick={() => {
            setHandedBack(true);
            screen.handBack();
          }}
        >
          {t("screen.handBack")}
        </Button>
      )}
      {state.kind === "signedOut" && (
        <Button
          variant="primary"
          onClick={() => {
            const here = window.location.pathname + window.location.search;
            leaveForSignIn(`/login?next=${encodeURIComponent(here)}`, "me");
          }}
        >
          {t("screen.signInAgain")}
        </Button>
      )}
    </>
  );
  // ⋯ and Try again, after Expand in the row.
  const moreButtons = (
    <>
      {(LIVE.has(state.kind) || keepSignIn) && (
        <ActionMenu
          label={t("screen.more")}
          actions={[
            ...(keepSignIn
              ? [
                  {
                    id: "keep-sign-in",
                    label: t("screen.keepSignIn"),
                    icon: KeyRound,
                    checked: keepSignIn.on,
                    note: t("screen.keepSignInNote"),
                    onSelect: () => keepSignIn.onChange(!keepSignIn.on),
                  },
                ]
              : []),
            ...(LIVE.has(state.kind)
              ? [
                  {
                    id: "sign-out",
                    label: t("screen.signOutEverywhere"),
                    icon: LogOut,
                    danger: true,
                    unavailable: working
                      ? t("screen.signOutWhileWorking")
                      : signInMayRemain
                        ? undefined
                        : t("screen.signOutAlreadyClear"),
                    onSelect: clear,
                  },
                ]
              : []),
          ]}
        />
      )}
      {/* A change of the switch that didn't take (WEB-U-475): said once, under the row; the item stays as it was. */}
      {keepSignIn?.failed && (
        <p className="type-small" data-tone="danger" role="status">
          {t("screen.keepSignInFailed")}
        </p>
      )}
      {/* Not for a screen that can't be opened (no desktop, not the owner's): trying again can't change that. */}
      {state.kind === "tooMany" && (
        <Button variant="secondary" onClick={screen.retry}>
          {t("common.tryAgain")}
        </Button>
      )}
    </>
  );
  // The lines under the row.
  // The kept sign-in's end, in plain words (ADR-0039 §6, amended for 18.0; WEB-U-475): with the installation's desktop
  // lifetime in hours when the signed-in answer gave it.
  const kept = keepSignIn?.on && (
    <p className="type-small muted">
      {keepSignIn.watching
        ? t("screen.keepSignInEndsWatching")
        : keepSignIn.lifetimeSeconds
          ? t("screen.keepSignInEnds", {
              hours: Math.round(keepSignIn.lifetimeSeconds / 3600),
            })
          : t("screen.keepSignInEndsUnknown")}
    </p>
  );
  const notes = (
    <>
      {kept}
      {/* Take over cancels the run as Stop does (ADR-0039 §5): said before the press, while one is running. */}
      {working && state.kind === "watching" && (
        <p className="type-small muted">{t("screen.takeOverStops")}</p>
      )}
      {/* The run's reset couldn't empty the browser (ADR-0039 §6): its earlier sign-ins may be there, and ⋯ clears them. */}
      {unclean && (
        <div className="stack">
          <p className="type-small" data-tone="danger">
            {t("screen.resetNotOk")}
          </p>
          {/* The action the warning names, where it names it (a UX review before 17.0). */}
          {/* Always with the warning (a reset that wasn't clean is itself why a sign-in may remain): disabled while the
              agent is still stopping, saying why (a pass over the pages before 17.0; WEB-U-335). */}
          <div className="screen-actions">
            <Button
              variant="secondary"
              onClick={clear}
              disabled={working}
              aria-describedby={working ? waitId : undefined}
            >
              {t("screen.signOut")}
            </Button>
          </div>
          {working && (
            <p id={waitId} className="type-small muted">
              {t("screen.signOutWhileWorking")}
            </p>
          )}
          {/* Its answer, under the button that asked (a pass over the pages before 17.0; WEB-U-331). */}
          {result}
        </div>
      )}
      {typing && (
        <>
          <p id={helpId} className="type-small muted">
            {t("screen.controlHelp")}
          </p>
          {/* With the switch on, its own line says when the sign-in ends, so this one would only repeat it. */}
          {!keepSignIn?.on && (
            <p className="type-small muted">{t("screen.controlSignIn")}</p>
          )}
        </>
      )}
      {!unclean && result}
    </>
  );
  return (
    <section
      ref={section}
      tabIndex={-1}
      className="screen-panel stack"
      aria-label={t("screen.title")}
    >
      {expanded && (
        <div className="split-heading">
          <h2 className="split-name" tabIndex={-1} ref={heading}>
            {t("screen.title")}
          </h2>
          <Button ref={toggle} variant="ghost" onClick={split.toggleFull}>
            <Icon
              glyph={split.mode === "full" ? MessageSquare : Maximize2}
              size={16}
            />
            {t(split.mode === "full" ? "files.showChat" : "files.fullWidth")}
          </Button>
          <Button
            variant="ghost"
            className="icon-button"
            aria-label={t("screen.closeExpanded")}
            title={t("screen.closeExpanded")}
            onClick={split.close}
          >
            <Icon glyph={X} size={16} />
          </Button>
          {/* Said once, and not a second status line: the panel has one (a UX review before 17.0). */}
          <p className="sr-only" aria-live="polite">
            {chat}
          </p>
        </div>
      )}
      {/* Expanded, the picture is held to the height left for it, and the lines take its width (screen.css). */}
      <div className="screen-body stack">
        {statusLine}
        {pictured && live && (
          <div
            className="segmented screen-mode"
            role="group"
            aria-label={t("screen.mode")}
          >
            {(["live", "replay"] as const).map((each) => (
              <Button
                key={each}
                variant="ghost"
                aria-pressed={mode === each}
                onClick={() => setMode(each)}
              >
                {t(each === "live" ? "screen.modeLive" : "screen.modeReplay")}
              </Button>
            ))}
          </div>
        )}
        {replaying ? (
          <Replay
            conversationId={conversationId}
            steps={steps}
            runStarts={runStarts}
          />
        ) : (
          <div
            ref={setSlot}
            className="screen-slot"
            data-room={roomed || undefined}
          >
            {roomed && !drawn && (
              <p className="screen-coming type-small muted">
                {t("screen.pictureComing")}
              </p>
            )}
          </div>
        )}
        <div className="screen-actions">
          {holdButtons}
          {/* Where the panel docks, as for a file: below it the panel already takes the column. */}
          {split.docks && !expanded && roomed && (
            <Button ref={expand} variant="ghost" onClick={split.expand}>
              <Icon glyph={Maximize2} size={16} />
              {t("screen.expand")}
            </Button>
          )}
          {moreButtons}
        </div>
        {notes}
      </div>
      {signingOut && (
        <SignOutDialog
          conversationId={conversationId}
          onClose={() => setSigningOut(false)}
          onDone={() => {
            setSigningOut(false);
            setAsked(before);
          }}
        />
      )}
    </section>
  );
}
