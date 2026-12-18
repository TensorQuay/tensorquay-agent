import { vi } from "vitest";

import { TranscriptStore } from "../transcript/store";

import { conversationId } from "./frames";

/** A stand-in for the browser's EventSource: a test opens it, sends its frames and sees it closed. */
export class Source extends EventTarget {
  readyState = 1;
  close = vi.fn(() => {
    this.readyState = 2;
  });
  send(data: unknown) {
    this.dispatchEvent(
      new MessageEvent("message", { data: JSON.stringify(data) }),
    );
  }
}

/** A store on such streams, with its animation frames on request and no wait for a stream to open. */
export function setup(now: () => number = () => 0) {
  const sources: Source[] = [];
  const urls: string[] = [];
  const scheduled: FrameRequestCallback[] = [];
  const store = new TranscriptStore({
    open: (url) => {
      const source = new Source();
      sources.push(source);
      urls.push(url);
      return source;
    },
    schedule: (callback) => {
      scheduled.push(callback);
      return scheduled.length;
    },
    cancel: vi.fn(),
    now,
    // No real timers: these tests don't concern the wait for a stream to open (WEB-U-160 does).
    wait: () => 0,
    stopWaiting: () => undefined,
  });
  store.connect(conversationId);
  return { store, sources, urls, scheduled };
}
