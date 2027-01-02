import { english, type Translate } from "../i18n/translate";

import { gatewayCode, gatewayKnown, knownFailure } from "./failure-keys";
import { runReason, type Copy } from "./notice-copy";
import { secondsLabel } from "./numbers";

export { gatewayCode, knownFailure };
type Run =
  | {
      code: string | null;
      reason: string | null;
      providerMessage?: string | null;
    }
  | undefined;

/**
 * A failed run's secondary code line: the provider's classification and status ("http 400"),
 * or a code this web has no words for (the gateway's too), after its plain sentence. Null when the words say it all.
 */
export function failureCode(run: {
  code: string | null;
  reason: string | null;
}): string | null {
  if (!run.code) return null;
  if (run.code === "provider_error") {
    // Our server's refusal: its words say it all, and a code it has no words for follows them.
    const gateway = gatewayCode(run.reason ?? "");
    if (gateway === null) return run.reason?.replace(ASKED_WAIT, "") ?? null;
    return gatewayKnown(gateway) ? null : gateway;
  }
  return knownFailure(run.code, run.reason ?? "") ? null : run.code;
}

/** A failed run as notice copy: what happened, worded when it is shown (WEB-U-723). */
export function failureCopy(
  code: string,
  reason: string,
  provider?: string | null,
): Copy {
  return { run: { code, reason, provider: provider ?? null } };
}

/** What happened, in the reader's language; "The run stopped" for a code without words, null with no code at all. */
export function failureReason(run: Run, t: Translate = english): string | null {
  if (!run?.code) return null;
  return t(
    runReason({
      code: run.code,
      reason: run.reason ?? "",
      provider: run.providerMessage ?? null,
    }),
  );
}

/** A busy server's own time, longer than a run waits: the runtime ends its reason with it (CORE-E-093, WEB-U-959). */
const ASKED_WAIT = /: asked to wait (\d+) s$/;

/** What the person can do next about a failed run; an administrator may have a step of their own (WEB-U-780). */
export function failureNext(
  run: Run,
  t: Translate = english,
  admin = false,
): string {
  const asked = ASKED_WAIT.exec(run?.reason ?? "")?.[1];
  if (run?.code === "provider_error" && asked)
    return t("fail.askedWaitNext", {
      duration: secondsLabel(Number(asked) * 1000, t),
    });
  const known = run?.code
    ? knownFailure(run.code, run.reason ?? "", run.providerMessage)
    : null;
  return t((admin && known?.admin) || (known?.next ?? "summary.failedNext"));
}

/** The most of a decision engine's reason the page shows; the runtime already bounds it (ADR-0013). */
export const ENGINE_WORDS_MAX = 200;

/**
 * A decision engine's own reason for stopping the run (ADR-0013's `Stop { reason }`, WEB-U-328), bounded, for after
 * the plain sentence; none for any other failure, whose recorded reason stays a diagnostic, or an empty reason.
 */
export function failureEngine(run: {
  code: string | null;
  reason: string | null;
}): string | null {
  if (run.code !== "decision_stop") return null;
  const words = (run.reason ?? "").trim();
  if (!words) return null;
  const letters = [...words];
  return letters.length > ENGINE_WORDS_MAX
    ? `${letters.slice(0, ENGINE_WORDS_MAX).join("")}…`
    : words;
}

/**
 * The provider's own words for a failed run, which lead its outcome (WEB-U-055); none when the gateway refused the
 * call itself, since the provider said nothing.
 */
export function failureProvider(run: {
  code: string | null;
  reason: string | null;
  providerMessage?: string | null;
}): string | null {
  if (run.code === "provider_error" && gatewayCode(run.reason ?? ""))
    return null;
  return run.providerMessage ?? null;
}
