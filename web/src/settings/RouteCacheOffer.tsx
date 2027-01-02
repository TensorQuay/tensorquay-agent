import { useT } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/translate";
import { Button } from "../ui/Button";

import type { CacheHint, ProbeResult, RouteItem } from "./admin/routes";
import type { Preset } from "./RouteForm";

/** What a route asks of its server's cache. */
export type Caching = Pick<RouteItem, "protocol" | "cache_hint" | "extra_body">;

/** The mark of the protocol Messages for what the server should keep; a refusal names it. */
const MARK = "cache_control";

type Offer = { words: MessageKey; value: CacheHint };

/**
 * What a check says about the cache of a Messages route (WEB-U-965), or null. Such a server keeps only what a request marks,
 * unless it caches by itself, which a check can't tell: a passed check offers the marks where the route sends none, and a
 * refusal that names them offers the way back.
 */
export function cacheOffer(
  result: ProbeResult,
  route: Caching | undefined,
  keyless: boolean,
): Offer | null {
  if (route?.protocol !== "anthropic_messages") return null;
  const marks = route.cache_hint === "anthropic_cache_control";
  if (result.state === "verified")
    return marks || keyless || MARK in route.extra_body
      ? null
      : { words: "models.cacheOff", value: "anthropic_cache_control" };
  const failure = result.observed.failure;
  const refused =
    (failure?.status === 400 || failure?.status === 422) &&
    failure.excerpt?.includes(MARK);
  return marks && refused
    ? { words: "models.cacheRefused", value: "none" }
    : null;
}

export function CacheOffer({
  offer,
  onSuggest,
}: {
  offer: Offer;
  onSuggest: (preset: Preset) => void;
}) {
  const t = useT();
  return (
    <div className="stack">
      <p className="type-small">{t(offer.words)}</p>
      <div>
        <Button
          variant="secondary"
          onClick={() => onSuggest({ field: "cache_hint", value: offer.value })}
        >
          {t("models.suggestEdit")}
        </Button>
      </div>
    </div>
  );
}
