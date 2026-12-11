import { ArrowDown } from "lucide-react";

import { useT } from "../i18n/I18nProvider";
import { IconAction } from "../ui/IconAction";

/**
 * Jump to latest as a round ↓ floating over the transcript's last lines, just above the composer: it takes no row of
 * its own, so the transcript keeps its whole height and nothing moves when it shows or goes (owner, 11 Dec 2026). Its
 * name and tooltip say what it does, with the count of new items only when there are any; the badge shows that count,
 * read once through the name.
 */
export function FollowControl({
  unseen,
  onResume,
}: {
  unseen: number;
  onResume: () => void;
}) {
  const t = useT();
  const name =
    unseen > 0 ? t("follow.jumpNew", { count: unseen }) : t("follow.jump");
  return (
    <div className="follow-controls">
      <span className="follow-jump">
        <IconAction
          glyph={ArrowDown}
          name={name}
          tip={name}
          round
          variant="secondary"
          onClick={onResume}
        />
        {unseen > 0 && (
          <span className="follow-count type-small" aria-hidden="true">
            {unseen > 99 ? "99+" : unseen}
          </span>
        )}
      </span>
    </div>
  );
}
