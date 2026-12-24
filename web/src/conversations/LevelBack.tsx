import { X } from "lucide-react";

import { useT } from "../i18n/I18nProvider";
import type { Model } from "../protocol/generated/api";
import { IconAction } from "../ui/IconAction";

import { modelLabels } from "./model-labels";
import { levelInForce, levelName } from "./ThinkingPicker";
import "../i18n/deferred-catalogue";

/**
 * The line a model switch earns when it took the task's own level back to the new model's default (ADR-0047). It loads
 * with that switch, off the task page's first scripts.
 */
export function LevelBack({
  models,
  route,
  onClose,
}: {
  models: Model[];
  /** The model the task is on now. */
  route: string;
  onClose: () => void;
}) {
  const t = useT();
  const reasoning = models.find((model) => model.name === route)?.reasoning;
  if (!reasoning) return null;
  return (
    <div className="choices-reset">
      <p className="type-small">
        {t("controls.thinkingReset", {
          level: levelName(levelInForce(reasoning, null), t),
          model: modelLabels(models, t).get(route) ?? route,
        })}
      </p>
      <IconAction
        glyph={X}
        name={t("common.close")}
        tip={t("common.close")}
        onClick={onClose}
      />
    </div>
  );
}
