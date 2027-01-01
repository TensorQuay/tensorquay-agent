"use client";

import { useState, type FormEvent } from "react";

import { newActionKey } from "../api/action-key";
import { ApiError } from "../api/error";
import { useT } from "../i18n/I18nProvider";
import type { MessageKey, Translate } from "../i18n/translate";
import { isUnlimited, UNLIMITED_TOKENS } from "../teams/unlimited";
import { Button } from "../ui/Button";
import { CheckRow } from "../ui/CheckRow";
import { Dialog } from "../ui/Dialog";
import { FormRefusal } from "../ui/FormRefusal";
import { Input } from "../ui/Input";
import { Select } from "../ui/Select";

import type { Limit, LimitsApi } from "./admin/limits";
import {
  APPLIES,
  canBeUnlimited,
  display,
  DURATIONS,
  durationUnit,
  type DurationUnit,
  hasCeiling,
  INPUT,
  NAMES,
  refusal,
  source,
} from "./limit-copy";

/** The problems that state the allowed range themselves: the line below the field doesn't say it again (WEB-U-733). */
const RANGE_PROBLEMS = new Set<string>([
  "limits.number",
  "limits.numberFrom",
  "limits.wholeNumber",
  "limits.wholeNumberFrom",
] satisfies MessageKey[]);

type FormProps = {
  item: Limit;
  /** Every limit as listed: a refusal names the one that stands in the way. */
  all: readonly Limit[];
  api: LimitsApi;
  onSaved: (item: Limit) => void;
  onReload: () => Promise<Limit | undefined>;
  onClose: () => void;
  /** Asks to reset a value set here to the configuration file's; absent, no reset is offered. */
  onReset?: (item: Limit) => void;
  /** What its list row adds of its own (a helper limit's), said whole here (17.3). */
  note?: string | null;
};

/**
 * The typed value and its save: the page's range check first, then the gateway's own reason (limit_out_of_range may
 * name a floor the page did not know), so the two can never disagree silently. A conflict asks to reload (slice 5 §5).
 */
function useLimitSave({ item, all, api, onSaved, onReload }: FormProps) {
  const { step } = INPUT[item.unit];
  const duration = item.unit === "seconds";
  const [unit, setUnit] = useState(durationUnit(item.value));
  const scaleOf = (value: DurationUnit) =>
    duration ? DURATIONS[value].seconds : INPUT[item.unit].scale;
  const scale = scaleOf(unit);
  const decimals = scale > step;
  const [current, setCurrent] = useState(item);
  // Unlimited is a tick, never its number: under it stands the default, ready for whoever takes the tick away.
  const typedFor = (from: Limit, unitScale: number) => {
    const value = isUnlimited(from.value) ? from.default : from.value;
    return isUnlimited(value) ? "" : String(value / unitScale);
  };
  const [unlimited, setUnlimited] = useState(isUnlimited(item.value));
  const [text, setText] = useState(typedFor(item, scale));
  const [problem, setProblem] = useState<MessageKey | null>(null);
  const [stale, setStale] = useState(false);
  const [pending, setPending] = useState(false);
  const ceiling = hasCeiling(current.max) && !canBeUnlimited(current);
  // The range in the unit edited, to two decimals at most and never beyond the gateway's bounds.
  const min = Math.ceil((current.min / scale) * 100 - 1e-6) / 100;
  const max = ceiling
    ? Math.floor((current.max / scale) * 100 + 1e-6) / 100
    : Infinity;
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const pattern = decimals ? /^\d+(\.\d+)?$/ : /^\d+$/;
    const typed = pattern.test(text.trim()) ? Number(text.trim()) : NaN;
    // The gateway's unit: memory in whole MiB, CPU in whole millicores.
    const value = unlimited
      ? UNLIMITED_TOKENS
      : Math.round((typed * scale) / step) * step;
    if (
      !Number.isSafeInteger(value) ||
      value < current.min ||
      (ceiling && value > current.max)
    ) {
      const [bounded, open] = decimals
        ? (["limits.number", "limits.numberFrom"] as const)
        : (["limits.wholeNumber", "limits.wholeNumberFrom"] as const);
      // Desktop environments at once can go up to Tasks running at once (ADR-0039 §10), which is its max as the
      // gateway lists it: above it, the rule and its number say why, not only a range (WEB-E2E-067).
      const overSlots =
        current.key === "desktop.max_sessions" &&
        ceiling &&
        Number.isSafeInteger(value) &&
        value > current.max;
      setProblem(
        overSlots ? "limits.orderDesktopNow" : ceiling ? bounded : open,
      );
      return;
    }
    setProblem(null);
    setPending(true);
    try {
      onSaved(
        await api.putLimit(current.key, value, current.version, newActionKey()),
      );
    } catch (error) {
      setProblem(refusal(error, current.key, value, all));
      setStale(error instanceof ApiError && error.code === "conflict");
    } finally {
      setPending(false);
    }
  }
  async function reload() {
    const fresh = await onReload();
    if (fresh) {
      const freshUnit = durationUnit(fresh.value);
      setCurrent(fresh);
      setUnit(freshUnit);
      setUnlimited(isUnlimited(fresh.value));
      setText(typedFor(fresh, scaleOf(freshUnit)));
    }
    setProblem(null);
    setStale(false);
  }
  /**
   * Changes a duration's unit and converts the typed value through whole seconds (what is saved), so 90 minutes reads
   * 1.5 hours, never 90 hours. Four decimals keep every whole second exact; a blank or unreadable value stays as typed.
   */
  function changeUnit(next: DurationUnit) {
    const typed = text.trim() === "" ? NaN : Number(text.trim());
    if (Number.isFinite(typed)) {
      const seconds = Math.round(typed * scale);
      setText(String(Number((seconds / scaleOf(next)).toFixed(4))));
    }
    setUnit(next);
  }
  return {
    current,
    duration,
    unit,
    changeUnit,
    decimals,
    text,
    setText,
    unlimited,
    setUnlimited: (on: boolean) => {
      setUnlimited(on);
      setProblem(null);
    },
    problem,
    stale,
    pending,
    min,
    max,
    submit,
    reload,
  };
}

/**
 * The range in the unit edited. A duration whose bounds aren't whole there reads each in its own ("From 1 s to 24 h."):
 * "From 0.02 to 1440." told nobody that one second is the least.
 */
function rangeOf(
  t: ReturnType<typeof useT>,
  { current, duration, unit, min, max }: ReturnType<typeof useLimitSave>,
) {
  const whole = (bound: number) => bound % DURATIONS[unit].seconds === 0;
  if (
    !duration ||
    (whole(current.min) && (max === Infinity || whole(current.max)))
  )
    return { min: String(min), max: String(max) };
  return {
    min: display(t, current.unit, current.min),
    max: max === Infinity ? "" : display(t, current.unit, current.max),
  };
}

/**
 * Edits one limit in the unit the page shows it in (memory in GiB, CPU in CPUs, a duration in its unit), with the allowed range stated; a value
 * set here can be reset from here, so a table row holds only Edit (UI-GUIDELINES §7).
 */
export function LimitForm(props: FormProps) {
  const { item, onClose, onReset } = props;
  const t = useT();
  const form = useLimitSave(props);
  const ceiling = form.max !== Infinity;
  const range = rangeOf(t, form);
  const rangeSaid = form.problem !== null && RANGE_PROBLEMS.has(form.problem);
  const applies = APPLIES[item.key];
  return (
    <Dialog
      open
      title={t("limits.editTitle", { name: t(NAMES[item.key]) })}
      onClose={() => {
        if (!form.pending) onClose();
      }}
    >
      {/* The page's range check and the gateway's reason speak, not the browser's own tooltip. */}
      <form
        method="post"
        className="stack"
        noValidate
        onSubmit={(event) => void form.submit(event)}
      >
        <div className={form.duration ? "limit-value" : undefined}>
          <Input
            label={t(INPUT[item.unit].label)}
            type="number"
            inputMode={form.decimals ? "decimal" : "numeric"}
            min={form.min}
            {...(ceiling ? { max: form.max } : {})}
            step={form.decimals ? "any" : 1}
            value={form.text}
            disabled={form.unlimited}
            onChange={(event) => form.setText(event.target.value)}
            aria-describedby={
              rangeSaid || form.unlimited ? undefined : "limit-range"
            }
            {...(form.problem ? { error: t(form.problem, range) } : {})}
          />
          {/* A unit change converts the number, and the range below follows it (WEB-U-041). */}
          {form.duration && (
            <Select
              label={t("limits.unit")}
              value={form.unit}
              onChange={(choice) => form.changeUnit(choice as DurationUnit)}
            >
              {(Object.keys(DURATIONS) as DurationUnit[]).map((unit) => (
                <option key={unit} value={unit}>
                  {t(DURATIONS[unit].choice)}
                </option>
              ))}
            </Select>
          )}
        </div>
        {canBeUnlimited(form.current) && (
          <CheckRow
            label={t("limits.unlimited")}
            checked={form.unlimited}
            onChange={(event) => form.setUnlimited(event.target.checked)}
            aria-describedby={form.unlimited ? "limit-unlimited" : undefined}
          />
        )}
        {form.unlimited && (
          <p id="limit-unlimited" className="type-small muted">
            {t("limits.unlimitedHint")}
          </p>
        )}
        {!rangeSaid && !form.unlimited && (
          <p id="limit-range" className="type-small muted">
            {t(ceiling ? "limits.rangeHint" : "limits.rangeHintFrom", range)}
          </p>
        )}
        {/* What its list row says of the value, whole here: the list keeps it to two lines (17.3). */}
        <LimitNotes item={item} />
        {props.note && (
          <span className="type-small limit-note">{props.note}</span>
        )}
        {/* When the change takes effect, where it differs from the page's rule (the Desktop limits). */}
        {applies && <p className="type-small muted">{t(applies.whole)}</p>}
        {/* The default and where the value comes from, out of the table (WEB-U-041). */}
        <p className="type-small muted">
          {t("limits.defaultIs", {
            value: display(t, item.unit, item.default),
          })}
          {" · "}
          {t(source(item))}
        </p>
        {onReset && form.current.last_set_by === "admin" && (
          <div>
            <Button
              variant="secondary"
              type="button"
              disabled={form.pending}
              onClick={() => onReset(form.current)}
            >
              {t("limits.resetToFile")}
            </Button>
          </div>
        )}
        <FormRefusal />
        <div className="dialog-actions">
          {form.stale && (
            <Button
              variant="secondary"
              type="button"
              onClick={() => void form.reload()}
            >
              {t("limits.reload")}
            </Button>
          )}
          <Button
            variant="secondary"
            type="button"
            disabled={form.pending}
            onClick={onClose}
          >
            {t("common.cancel")}
          </Button>
          <Button type="submit" loading={form.pending}>
            {t("limits.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

/**
 * What differs from the configuration file, in words. At load the gateway moves a stored value the file's bounds no
 * longer allow to the nearest bound and keeps the old one (`clamped_from`), so the row shows the bound and the note what
 * it was; or the file set a value below what can be set here. As words, so a list row can keep them to one line (17.3).
 */
export function limitNoteWords(item: Limit, t: Translate): string[] {
  const shown = (value: number) => display(t, item.unit, value);
  const clamped = item.clamped_from;
  return [
    clamped !== null && (clamped > item.max || clamped < item.min)
      ? clamped > item.max
        ? t("limits.clampedDown", { was: shown(clamped), max: shown(item.max) })
        : t("limits.clampedUp", { was: shown(clamped), min: shown(item.min) })
      : null,
    item.below_floor && item.value < item.min
      ? t("limits.belowFloorWords", {
          value: shown(item.value),
          floor: shown(item.min),
        })
      : null,
  ].filter((words): words is string => words !== null);
}

/** The same notes in the limit's Edit dialog, each on its own line, whole. */
function LimitNotes({ item }: { item: Limit }) {
  const t = useT();
  return (
    <>
      {limitNoteWords(item, t).map((words) => (
        <span key={words} className="type-small limit-note">
          {words}
        </span>
      ))}
    </>
  );
}
