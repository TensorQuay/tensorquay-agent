import { Brain } from "lucide-react";

import { useT } from "../i18n/I18nProvider";
import type { Translate } from "../i18n/translate";
import type { Model } from "../protocol/generated/api";
import { MenuButton } from "../ui/MenuButton";

/** A route's levels (GET /models): the administrator's allowed list in order, and the one tasks start with. */
export type Reasoning = Model["reasoning"];

/** A level in the person's words: the usual ones translated, any other as the administrator wrote it (ADR-0047). */
export function levelName(level: string, t: Translate) {
  return t("thinking.level", { level });
}

/** The level in force: the task's when the route still offers it, else the route's default (ADR-0047). */
export function levelInForce(
  reasoning: NonNullable<Reasoning>,
  level: string | null | undefined,
) {
  return level && reasoning.allowed.includes(level) ? level : reasoning.default;
}

/**
 * How much the agent thinks before it answers, beside the model and environment (ADR-0047). Only a route that takes a
 * level offers the choice; picking the route's default answers null, so the task follows that default even when an
 * administrator changes it later.
 */
export function ThinkingPicker({
  reasoning,
  level,
  onChange,
  disabled = false,
  disabledReason,
  placement,
}: {
  /** The model's levels; null for a model that takes none, undefined while the models load. */
  reasoning: Reasoning | undefined;
  /** The task's chosen level; null or undefined for the route's default. */
  level: string | null | undefined;
  onChange: (level: string | null) => void;
  disabled?: boolean;
  disabledReason?: string | undefined;
  placement?: "below-start" | "below-end" | "above-start" | undefined;
}) {
  const t = useT();
  if (!reasoning) return null;
  return (
    <MenuButton
      label={t("picker.thinking")}
      value={levelInForce(reasoning, level)}
      onChange={(chosen) =>
        onChange(chosen === reasoning.default ? null : chosen)
      }
      disabled={disabled}
      disabledReason={disabledReason}
      {...(placement ? { placement } : {})}
      icon={Brain}
      // A lone "Medium" beside the model's name says nothing of what it is (found in review on 21 Dec 2026).
      iconWithName
      options={reasoning.allowed.map((allowed) => {
        const name = levelName(allowed, t);
        // The default is marked in the list; the closed button names the level alone.
        return allowed === reasoning.default
          ? {
              id: allowed,
              label: t("picker.thinkingDefault", { level: name }),
              chosen: name,
            }
          : { id: allowed, label: name };
      })}
    />
  );
}
