"use client";

import { X } from "lucide-react";
import { useRef } from "react";

import { useComposerHandoff } from "../transcript/composer-handoff";
import { IconAction } from "../ui/IconAction";
import { useHandOn } from "../ui/use-hand-on";

/**
 * A New task chip's X (WEB-U-589): the chip goes with it, so if the X still has the focus then, the other chip's X takes
 * it, or the composer's message box when no chip is left (in its kept form, never on a touch screen), not the page.
 */
export function ChipRemove({
  name,
  onClick,
}: {
  name: string;
  onClick: () => void;
}) {
  const own = useRef<HTMLButtonElement>(null);
  const handToBox = useComposerHandoff();
  useHandOn(own, {
    list: ".composer-chips",
    controls: ".composer-chip-remove button",
    fallback: () => handToBox?.(),
  });
  return (
    <IconAction
      ref={own}
      className="composer-chip-remove"
      glyph={X}
      name={name}
      tip={name}
      onClick={onClick}
    />
  );
}
