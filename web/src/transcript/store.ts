import { pathFor } from "../api/operations";
import { openEventStream } from "../api/stream";
import type { Conversation } from "../protocol/generated/api";
import { parseFrame } from "../protocol/validate";

import { message, type Copy } from "./notice-copy";
import { PUBLISH_FALLBACK_MS } from "./publish-timing";
import { applyAt, emptyTranscript, SequenceGap } from "./reducer";
import type { Transcript } from "./types";

type Source = EventTarget & { close: () => void; readyState: number };

/**
 * How long a task's stream may stay silent before it is opened again (TEST-PLAN §19a, guardrails §5.4). A stream answers
 * at once when it can (its headers, then the session frame); one that neither opens nor fails this long has stalled,
 * and waiting longer only leaves the page on "Sending…". Each restart waits twice as long, up to the cap.
 */
export const STREAM_OPEN_WAIT_MS = 8_000;
export const STREAM_OPEN_MAX_WAIT_MS = 60_000;
export { PUBLISH_FALLBACK_MS };
/** Each wait varies by up to a fifth either way, so many pages that lost their streams at once don't retry at once. */
const STREAM_OPEN_JITTER = 0.2;
/**
 * How long the stream may still deliver a run's end after the task's record said the run ended, before the page reads
 * the events itself (WEB-U-468): a proxy that buffers the stream opened it and delivered the run's start, then held its
 * end back, so the header read Done while the transcript stayed on "Working…" with Stop and nothing gave Send back.
 */
export const CATCH_UP_WAIT_MS = 3_000;
/**
 * How long a task page's first load may hold its history back (WEB-U-580). The stream replays a task's history a page
 * at a time, and the page showed each part as it came, its view running down the task to the end (the Product Owner's
 * report, 15 Dec 2026; docs/design/open-at-end.md). The history now shows when the replay ends; a replay still going after
 * this long shows as it comes, as before, so a slow link never looks at an empty page for long.
 */
export const REPLAY_HOLD_MAX_MS = 10_000;

/** A page of the task's stored events, as the events route answers without `stream=1`. */
type EventPage = { items: unknown[]; next_after: number | null };
/** What the page needs of the task's record: whether a run is going, and the record's last activity. */
type Record = { run_status?: string | undefined; last_activity_at: string };
type Dependencies = {
  open: (url: string) => Source;
  schedule: typeof requestAnimationFrame;
  cancel: typeof cancelAnimationFrame;
  /** The stream or the task was refused: the page asks who is signed in and whether the task is still theirs. */
  onClosed?: () => void;
  /** The gateway answers again after it refused the stream. */
  onBack?: () => void;
  /** The stream is open again after a rest: what no stream replays may have come meanwhile (WEB-U-961). */
  onAwake?: () => void;
  /** Wall-clock milliseconds for live-only limits; defaults to Date.now. */
  now?: () => number;
  /** The reader's clock minus the server's, null while no answer gave it (WEB-U-732). */
  serverOffset?: () => number | null;
  /** Runs `run` after `ms` (a timer); defaults to the browser's. */
  wait?: (run: () => void, ms: number) => number;
  stopWaiting?: (handle: number) => void;
  /** A number in [0, 1) for the waits' jitter; defaults to Math.random. */
  random?: () => number;
  /** Runs `run` after `ms`, for the publish's timer; defaults to the browser's. */
  later?: (run: () => void, ms: number) => number;
  stopLater?: (handle: number) => void;
  /** Reads the events after a sequence without the stream, a page at a time; without it the page never catches up. */
  read?: (after: number) => Promise<unknown>;
  /** Reads the task's record again, when an open stream goes silent during a run. */
  readRecord?: () => Promise<unknown>;
  /** How long a first load may hold its replayed history back (WEB-U-580); without it, frames show as they come. */
  hold?: number;
};
type Applied = Pick<Snapshot, "transcript" | "connection">;
type Snapshot = {
  transcript: Transcript;
  connection: "connecting" | "live" | "reconnecting" | "closed";
  /**
   * The task as its stream's opening frame said it stands, only while the first load's history still replays. Until its
   * end `transcript.run` is whichever old run is passing by, so what goes on now (the header, the box, Stop) is read
   * here (WEB-U-617).
   */
  opening?: Transcript;
};

/** Applies every frame immediately while publishing at most once per browser animation frame. */
export class TranscriptStore {
  private snapshot: Applied = {
    transcript: emptyTranscript(),
    connection: "connecting",
  };
  private readonly initial: Snapshot = this.snapshot;
  /** What the page reads, and was last told of. */
  private shown: Snapshot = this.initial;
  private readonly listeners = new Set<() => void>();
  private source: Source | null = null;
  private detach: (() => void) | null = null;
  private pending: number | null = null;
  /** The publish's timer, beside the pending frame. */
  private fallback: number | null = null;
  /** The wait for the current stream to open, while it hasn't. */
  private waiting: number | null = null;
  private conversation = "";
  private restarts = 0;
  private disposed = false;
  /** Out of sight, without a stream (WEB-U-961), and back from there, until the stream is open. */
  private resting = false;
  private waking = false;
  /** The task's record as the page last read it, and the catch-up it may have started (WEB-U-468). */
  private stored: Record | null = null;
  private catchingUp: number | null = null;
  /** The wait for a frame on an open stream while a run goes, and how many such waits passed in a row. */
  private quiet: number | null = null;
  private silences = 0;
  private reading = false;
  /**
   * What the page reads while a first load's replay is held (WEB-U-580): the store as it was when the load began. The
   * store applies every frame meanwhile (the catch-up and quiet checks read it); only the page waits.
   */
  private held: Applied | null = null;
  /** A first load's history hasn't all come, across a dropped stream too, and how the task stood as it opened. */
  private replaying = false;
  private opening: Transcript | undefined;
  /** How many frames the current stream has brought: its first is a session frame, and the next of those closes its replay. */
  private frames = 0;
  /** The stream was opened again, and what it missed hasn't all come: those frames are old, not live (WEB-U-732). */
  private missed = false;
  /** What the stream said of the latest message as it opened, before the history that clears those words (WEB-U-611). */
  private said: Pick<Transcript, "banner" | "bannerEndsOnReconnect"> | null =
    null;
  /** The hold's bound. */
  private holding: number | null = null;

  constructor(
    private readonly dependencies: Dependencies = {
      open: openEventStream,
      schedule: (callback) => requestAnimationFrame(callback),
      cancel: (handle) => cancelAnimationFrame(handle),
    },
  ) {}

  getSnapshot = (): Snapshot => this.shown;
  getServerSnapshot = (): Snapshot => this.initial;
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  connect(conversation: string): void {
    this.disposed = false;
    this.resting = false;
    if (this.conversation !== conversation) {
      this.snapshot = {
        transcript: emptyTranscript(),
        connection: "connecting",
      };
      this.restarts = 0;
      this.held = null;
      this.replayed();
      this.shown = this.snapshot;
    }
    this.conversation = conversation;
    // A page that shows nothing of the task yet holds its replay; one that does already shows the task.
    if (this.held !== null || this.snapshot.transcript.lastSeq === 0)
      this.hold();
    this.open(false);
  }

  /** Lets go of the stream while nobody looks (WEB-U-961); a read of the events that is under way may still end. */
  rest(): void {
    if (this.disposed) return;
    this.release();
    this.resting = true;
    this.close();
  }

  /** Goes on from the last event that came. */
  wake(): void {
    if (!this.resting || this.disposed) return;
    this.resting = false;
    this.waking = true;
    const begun = this.snapshot.transcript.lastSeq > 0;
    if (!begun) this.hold();
    this.open(begun);
  }

  /** Holds what the page reads until the replay ends, within the bound (WEB-U-580). */
  private hold(): void {
    const bound = this.dependencies.hold;
    if (bound === undefined) return;
    this.held ??= this.snapshot;
    this.replaying = true;
    this.stopHold();
    const wait =
      this.dependencies.wait ?? ((run, ms) => window.setTimeout(run, ms));
    this.holding = wait(() => {
      this.holding = null;
      this.release();
    }, bound);
  }

  /** Shows the task as the store has it, and from now on each frame as it comes. */
  private release(): void {
    this.stopHold();
    if (this.held === null) return;
    this.held = null;
    this.update(this.snapshot);
  }

  /**
   * How the task stands while its history loads: as the stream's opening says and then, since a slow line can take long
   * and runs end and start meanwhile, as its record says every 3 s. The gateway closes a replay, but not an empty one: a
   * stream that opens again after a drop may have nothing left to replay. Then the history is in when the transcript has
   * come to the run that goes or, if none goes, when nothing has come since the last question.
   */
  private begin(opening: Transcript): void {
    this.opening = opening;
    const { readRecord } = this.dependencies;
    if (!readRecord) return;
    const wait =
      this.dependencies.wait ?? ((run, ms) => window.setTimeout(run, ms));
    let now = opening;
    let last = opening.lastSeq;
    const ask = () =>
      wait(() => {
        if (this.disposed || this.opening !== now) return;
        void readRecord()
          .then((record) => {
            if (this.opening !== now) return;
            const { run_id, run_status = "idle" } = record as Conversation;
            const { run, lastSeq } = this.snapshot.transcript;
            const goes = run_status === "running";
            if (
              this.snapshot.connection === "live" &&
              opening.lastSeq > 0 &&
              (run_id ? run.id === run_id : lastSeq === last)
            )
              this.replayed();
            else {
              last = lastSeq;
              this.opening = now = {
                ...now,
                // The page's own record is older than this one: the header reads this (runPresentation).
                lastSeq: 1,
                sandbox: goes
                  ? "busy"
                  : now.sandbox === "busy"
                    ? "ready"
                    : now.sandbox,
                run: { id: run_id ?? null, status: run_status },
              };
              ask();
            }
            this.update(this.snapshot);
          })
          .catch(ask);
      }, CATCH_UP_WAIT_MS);
    ask();
  }

  /** The history is in: from now on the transcript's last run is the one that goes, or the last that went. */
  private replayed(): void {
    this.replaying = false;
    this.opening = undefined;
  }

  private stopHold(): void {
    if (this.holding === null) return;
    const stop =
      this.dependencies.stopWaiting ??
      ((handle) => window.clearTimeout(handle));
    stop(this.holding);
    this.holding = null;
  }

  /**
   * The task's record, each time the page reads it: a run the record says ended (its last activity at or after the
   * run's start, WEB-U-414) that the stream still shows going starts the catch-up wait; the run's end arriving in time
   * stops it.
   */
  record(status: string | undefined, at: string): void {
    this.stored = { run_status: status, last_activity_at: at };
    // A task that never ran has next to nothing to replay, and the gateway closes an empty replay with nothing: it shows
    // as it comes (WEB-U-580).
    if (!status || status === "idle") {
      this.replayed();
      this.release();
    }
    this.judge();
  }

  private judge(): void {
    if (this.disposed || this.catchingUp !== null || this.reading) return;
    if (!this.behind()) return;
    const { lastSeq } = this.snapshot.transcript;
    const wait =
      this.dependencies.wait ?? ((run, ms) => window.setTimeout(run, ms));
    this.catchingUp = wait(() => {
      this.catchingUp = null;
      // A held replay that still moves is on its way to that end (WEB-U-580).
      if (this.held !== null && this.snapshot.transcript.lastSeq > lastSeq)
        this.judge();
      else if (this.behind()) void this.catchUp();
    }, CATCH_UP_WAIT_MS);
  }

  /** The record says the run ended and the stream hasn't delivered its end. */
  private behind(): boolean {
    const { run, runs } = this.snapshot.transcript;
    const stored = this.stored;
    if (!stored || run.status !== "running" || !run.id) return false;
    const status = stored.run_status;
    if (!status || status === "running" || status === "idle") return false;
    const started = runs[run.id];
    return (
      started !== undefined &&
      Date.parse(started.startedAt) <= Date.parse(stored.last_activity_at)
    );
  }

  /**
   * Reads the events the stream hasn't delivered, from the last one applied, a page at a time, then opens the stream
   * again from where the read ended. A read that fails is a restart (the open wait's budget).
   */
  private async catchUp(): Promise<void> {
    const read = this.dependencies.read;
    if (!read || this.reading || this.disposed) return;
    this.release();
    this.reading = true;
    this.stopCatchUp();
    this.stopQuiet();
    this.update({ ...this.snapshot, connection: "reconnecting" });
    let after = this.snapshot.transcript.lastSeq;
    let failed = false;
    try {
      for (;;) {
        const page = (await read(after)) as EventPage;
        if (this.disposed) return;
        for (const item of page.items) this.receive(JSON.stringify(item));
        if (page.next_after === null || page.next_after <= after) break;
        after = page.next_after;
      }
      this.replayed();
    } catch {
      failed = true;
    } finally {
      this.reading = false;
    }
    if (this.disposed) return;
    if (failed) this.recover();
    else {
      this.update({ ...this.snapshot, connection: "reconnecting" });
      this.open(true);
    }
  }

  private stopCatchUp(): void {
    if (this.catchingUp === null) return;
    const stop =
      this.dependencies.stopWaiting ??
      ((handle) => window.clearTimeout(handle));
    stop(this.catchingUp);
    this.catchingUp = null;
  }

  /**
   * An open stream silent while a run goes: after the open wait's time (doubling to its cap, jittered) the record is
   * read again, and a run it says ended is caught up on; one it says running waits twice as long. Never a steady
   * poll, and silence alone never reads the events (a long step is quiet).
   */
  private watchQuiet(): void {
    this.stopQuiet();
    const readRecord = this.dependencies.readRecord;
    if (!readRecord || this.snapshot.transcript.run.status !== "running")
      return;
    const wait =
      this.dependencies.wait ?? ((run, ms) => window.setTimeout(run, ms));
    this.quiet = wait(() => {
      this.quiet = null;
      if (this.disposed || this.snapshot.transcript.run.status !== "running")
        return;
      this.silences += 1;
      void readRecord()
        .then((record) => {
          if (this.disposed) return;
          const { run_status, last_activity_at } = record as Record;
          this.stored = { run_status, last_activity_at };
          if (this.behind()) void this.catchUp();
          else this.watchQuiet();
        })
        .catch(() => {
          if (!this.disposed) this.watchQuiet();
        });
    }, this.backOff(this.silences));
  }

  private stopQuiet(): void {
    if (this.quiet === null) return;
    const stop =
      this.dependencies.stopWaiting ??
      ((handle) => window.clearTimeout(handle));
    stop(this.quiet);
    this.quiet = null;
  }

  /** The open wait's schedule: doubling from its base to its cap, each varied by up to a fifth. */
  private backOff(times: number): number {
    const random = this.dependencies.random ?? Math.random;
    const base = Math.min(
      STREAM_OPEN_WAIT_MS * 2 ** times,
      STREAM_OPEN_MAX_WAIT_MS,
    );
    return Math.round(
      base * (1 - STREAM_OPEN_JITTER + 2 * STREAM_OPEN_JITTER * random()),
    );
  }

  dispose(): void {
    this.disposed = true;
    this.close();
    // A hold stays: the same store connected again (an effect run again) goes on holding, within a new bound.
    this.stopHold();
    this.stopCatchUp();
    this.stopQuiet();
    this.stopPublishing();
    // Subscribers stay: they unsubscribe themselves (useSyncExternalStore does, on unmount), and a store connected
    // again after dispose (an effect re-run on the same store) must still notify them.
  }

  private close(): void {
    this.stopWait();
    this.stopQuiet();
    this.detach?.();
    this.detach = null;
    this.source?.close();
    this.source = null;
  }

  private open(resume: boolean): void {
    this.close();
    if (this.resting) return;
    const query = new URLSearchParams({ stream: "1", protocol: "1" });
    if (resume) query.set("after", String(this.snapshot.transcript.lastSeq));
    const url = pathFor("events", { id: this.conversation }, query);
    const source = this.dependencies.open(url);
    this.source = source;
    this.frames = 0;
    this.missed = resume;
    this.said = null;
    const message = (event: Event) => {
      if (
        !(event instanceof MessageEvent) ||
        this.disposed ||
        this.source !== source
      )
        return;
      const data: unknown = event.data;
      this.receive(data);
    };
    const opened = () => {
      this.stopWait();
      // Back after a drop: a banner a stream error raised before it is over, as the reconnect line is; the replay
      // shows what happened (UI-GUIDELINES §14, WEB-U-234). A session.ready alone isn't a reconnect: the gateway sends
      // one on every sandbox change. A quota notice stays even then: the gateway says it once per run, live only.
      const { transcript } = this.snapshot;
      const back =
        this.snapshot.connection === "reconnecting" &&
        transcript.bannerEndsOnReconnect;
      this.update({
        transcript: back
          ? { ...transcript, banner: null, bannerEndsOnReconnect: false }
          : transcript,
        connection: "live",
      });
      if (this.waking) {
        this.waking = false;
        this.dependencies.onAwake?.();
      }
      this.silences = 0;
      this.watchQuiet();
    };
    const failed = () => {
      this.release();
      // The browser opens the same source again, and that stream begins anew.
      this.frames = 0;
      this.missed = true;
      this.said = null;
      this.update({ ...this.snapshot, connection: "reconnecting" });
      if (source.readyState !== 2) return;
      this.dependencies.onClosed?.();
      this.stopWait();
      this.stopQuiet();
      this.refused(source, this.backOff(this.silences++));
    };
    source.addEventListener("message", message);
    source.addEventListener("open", opened);
    source.addEventListener("error", failed);
    this.detach = () => {
      source.removeEventListener("message", message);
      source.removeEventListener("open", opened);
      source.removeEventListener("error", failed);
    };
    this.awaitOpen(source);
  }

  /**
   * A browser gives a stream up for good at any answer but a stream, such as a proxy's 502 while the gateway restarts
   * (WEB-U-622). It is opened again once the task's record can be read, unless the answer is that this person may not
   * read it. The waits for that stay short, so a page is back soon after a long outage; only a stream that is refused
   * while the record can be read waits longer each time.
   */
  private refused(source: Source, ms: number): void {
    const { readRecord } = this.dependencies;
    if (!readRecord) {
      this.update({ ...this.snapshot, connection: "closed" });
      return;
    }
    const wait =
      this.dependencies.wait ?? ((run, ms) => window.setTimeout(run, ms));
    this.waiting = wait(() => {
      this.waiting = null;
      const here = () => !this.disposed && this.source === source;
      readRecord().then(
        () => {
          if (!here()) return;
          this.dependencies.onBack?.();
          this.open(true);
        },
        (error: unknown) => {
          if (!here()) return;
          const { status = 0 } = error as { status?: number };
          if (status >= 401 && status <= 404) {
            this.update({ ...this.snapshot, connection: "closed" });
            this.dependencies.onClosed?.();
          } else this.refused(source, this.backOff(0));
        },
      );
    }, ms);
  }

  /** Opens the stream again if it neither opens nor fails in time, waiting longer after each restart. */
  private awaitOpen(source: Source): void {
    const wait =
      this.dependencies.wait ?? ((run, ms) => window.setTimeout(run, ms));
    const ms = this.backOff(this.restarts);
    this.waiting = wait(() => {
      this.waiting = null;
      if (this.disposed || this.source !== source) return;
      // A proxy can hold the headers back too: the events are read without the stream before it is opened again,
      // so the page shows the run meanwhile (WEB-U-468).
      if (this.dependencies.read) void this.catchUp();
      else this.recover();
    }, ms);
  }

  private stopWait(): void {
    if (this.waiting === null) return;
    const stop =
      this.dependencies.stopWaiting ??
      ((handle) => window.clearTimeout(handle));
    stop(this.waiting);
    this.waiting = null;
  }

  private receive(data: unknown): void {
    try {
      if (typeof data !== "string") throw new Error("Invalid event"); // copy-lint: not user copy
      const frame = parseFrame(data);
      const previous = this.snapshot.transcript;
      let transcript = applyAt(
        previous,
        frame,
        (this.dependencies.now ?? Date.now)(),
        this.replaying || this.reading || this.missed
          ? (this.dependencies.serverOffset?.() ?? null)
          : undefined,
      );
      this.frames += 1;
      // The gateway says why the latest message failed right after the stream's first frame, and the runs replayed
      // behind it clear that: it is said again after them, if the task still stands so (WEB-U-611).
      if (frame.type === "error" && this.frames === 2) {
        const { banner, bannerEndsOnReconnect } = transcript;
        this.said = { banner, bannerEndsOnReconnect };
      } else if (frame.type === "session.ready" && this.said) {
        if (frame.sandbox.state === "failed")
          transcript = { ...transcript, ...this.said };
        this.said = null;
      }
      if (transcript.lastSeq > previous.lastSeq) this.restarts = 0;
      // The stream opens with how the task stands, and why its latest message failed; the replay comes behind that.
      if (frame.type === "session.ready" && this.frames > 1) this.replayed();
      else if (this.replaying && this.frames <= 2 && frame.type !== "event")
        // Busy is a run, whose id comes with the history.
        this.begin({
          ...transcript,
          run: {
            id: null,
            status: transcript.sandbox === "busy" ? "running" : "idle",
          },
        });
      this.update({ transcript, connection: "live" });
      // A held replay ends with the task's current state, the stream's second session frame (WEB-U-580). An error frame
      // doesn't end it: the gateway says that the latest message failed before it replays the history, and an error
      // that ends the stream closes it, which does.
      if (frame.type === "session.ready" && this.frames > 1) {
        this.missed = false;
        this.release();
      }
      if (transcript.run.status !== "running") this.stopCatchUp();
      if (!this.reading) {
        this.silences = 0;
        this.watchQuiet();
      }
      if (frame.type === "error" && frame.code === "seq_gap") this.recover();
    } catch (error) {
      // Text that can't be read at all is a half event: after a drop, WebKit (Safari) glues the next stream's first
      // event onto the half that it had (WEB-U-620).
      if (error instanceof SequenceGap || error instanceof SyntaxError)
        this.recover();
      else this.fail(message("stream.invalid"));
    }
  }

  private recover(): void {
    this.release();
    if (++this.restarts > 5) {
      this.fail(message("stream.reconnectFailed"));
      return;
    }
    this.update({ ...this.snapshot, connection: "reconnecting" });
    this.open(true);
  }

  private fail(copy: Copy): void {
    this.release();
    this.close();
    this.update({
      transcript: {
        ...this.snapshot.transcript,
        banner: copy,
        bannerEndsOnReconnect: false,
      },
      connection: "closed",
    });
  }

  private update(snapshot: Applied): void {
    this.snapshot = snapshot;
    const { transcript, connection } = this.held ?? snapshot;
    const { opening, shown } = this;
    // While the history is held back only the opening can change what the page reads.
    if (this.held && shown.opening === opening) return;
    this.shown = { transcript, connection, ...(opening && { opening }) };
    if (this.pending !== null || this.fallback !== null || this.disposed)
      return;
    const later =
      this.dependencies.later ?? ((run, ms) => window.setTimeout(run, ms));
    // Either may call back at once (tests' do): each is pending only if it hasn't run yet.
    let timed = false;
    const timer = later(() => {
      timed = true;
      this.fallback = null;
      this.publish();
    }, PUBLISH_FALLBACK_MS);
    if (timed) return;
    this.fallback = timer;
    let ran = false;
    const handle = this.dependencies.schedule(() => {
      ran = true;
      this.pending = null;
      this.publish();
    });
    if (!ran) this.pending = handle;
  }

  /** Tells every subscriber, once, whichever of the frame and the timer came first; the other is stopped. */
  private publish(): void {
    this.stopPublishing();
    for (const listener of this.listeners) listener();
  }

  private stopPublishing(): void {
    if (this.pending !== null) this.dependencies.cancel(this.pending);
    this.pending = null;
    if (this.fallback !== null) {
      const stop =
        this.dependencies.stopLater ??
        ((handle) => window.clearTimeout(handle));
      stop(this.fallback);
    }
    this.fallback = null;
  }
}
