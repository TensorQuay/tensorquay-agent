"use client";

import { useLayoutEffect } from "react";

import type { Transcript } from "../transcript/types";

import { useScreenAutoOpen } from "./auto-open";
import { signInMayRemain, useScreenLines, waitsAfterHandBack } from "./notices";
import type { ScreenOutputs } from "./outputs";

/**
 * What only a Desktop's task needs on its page: the notices of its screen, and the Screen tab opening by itself. Loaded
 * with the first such task or notice, as the team's layer is (WEB-U-749, WEB-U-014). It draws nothing itself: the page
 * places the lines it gives.
 */
export function ScreenLayer({
  conversationId,
  desktop,
  notices,
  transcript,
  connection,
  docks,
  panel,
  onOutputs,
}: {
  conversationId: string;
  desktop: boolean;
  notices: boolean;
  transcript: Transcript;
  connection: string;
  docks: boolean;
  panel: Parameters<typeof useScreenAutoOpen>[0]["panel"];
  onOutputs: (outputs: ScreenOutputs) => void;
}) {
  const screen = useScreenLines({
    conversationId,
    desktop,
    notices,
    live: transcript.screenNotices,
    connection,
  });
  useScreenAutoOpen({ conversationId, desktop, transcript, docks, panel });
  const mayRemain = signInMayRemain(screen.notices, transcript.runs);
  const handedBack = waitsAfterHandBack(screen.notices, transcript.runs);
  useLayoutEffect(() => {
    onOutputs({
      lines: screen.lines,
      takenOver: screen.takenOver,
      signInMayRemain: mayRemain,
      handedBack,
    });
  }, [screen, mayRemain, handedBack, onOutputs]);
  return null;
}
