import type { Attachments } from "../files/use-attachments";
import type { Conversation, Watcher } from "../protocol/generated/api";
import type { Transcript } from "../transcript/types";

import type { Own } from "./decisions";
import type { Parts } from "./parts";

/** A point to go on from, as a turn's button gives it. */
export type Point = {
  /** The first message that is left out. */
  from: number;
  /** Before a message of its own (a turn that failed or was stopped), or after an answer. */
  before: boolean;
  /** The person's own words in the turn they pressed; null for a turn no person typed, and after an answer. */
  own: Own | null;
  /** One answer further back than the turn that was pressed: it was refused again behind a part that was left out. */
  further: boolean;
  /** The answers that are in and will be left out, each by its message. */
  answers: readonly string[];
  /** What the agent had just read before each refusal there, which it is told not to read again. */
  read: Read;
};

/** Files and pages by name, and whether a command's output was among it: of a command nothing is named. */
export type Read = { names: readonly string[]; command: boolean };

/** What the page shows as its person presses: the gateway changes nothing that they haven't seen. */
export type Seen = { last_seq: number; left_out: Parts };

/** After a change: what is said once, and where the focus goes: to the box, or to the turn that begins at this event. */
export type Landing = { said: string; focus: "box" | number };

/** The message box, as it is now. */
export type Box = {
  draft: string;
  setDraft: (text: string) => void;
  files: Pick<Attachments, "items" | "adopt" | "remove">;
};

/** What a task's page lends to going back, for the task's own person. The same object until one of its values changes. */
export type Going = {
  task: Pick<Conversation, "id" | "team">;
  /** A message waits. */
  waits: boolean;
  /** The agent works, or a message is on its way. */
  works: boolean;
  /** The newest message has no run, though nothing works: its sandbox was lost. */
  unanswered: boolean;
  watchers: readonly Watcher[];
  /** The task has a Desktop. */
  desktop: boolean;
  /** The page as it is when a button is pressed. */
  page: () => {
    transcript: Transcript;
    leftOut: Parts;
    actions: Pick<Box, "draft" | "setDraft"> & {
      /**
       * Sends a message; `again`: it didn't come from the box, which stays as it is; `anew`: once its turn stands in the
       * task, the same words are another message.
       */
      send: (
        text: string,
        attachments?: readonly string[],
        again?: boolean,
        anew?: boolean,
      ) => Promise<boolean>;
    };
    attachments: Box["files"];
  };
};

/** What the task's page lends the parts that go back and bring back. The same object until one of those changes. */
export type GoBack = {
  /** The task. */
  id: string;
  /** Why no turn can be gone back to now. */
  why: "working" | "waiting" | "unanswered" | "helper" | null;
  /** The team the task led has ended: none of its helpers works any more, so they keep nothing in. */
  teamEnded: boolean;
  seen: () => Seen;
  box: () => Box;
  /** Opens the question for a point. */
  ask: (point: Point) => void;
  done: (landing: Landing) => void;
};
