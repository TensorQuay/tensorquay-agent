"use client";

import "./sound-catalogue";
import { useQuery } from "@tanstack/react-query";
import type { ReactNode } from "react";

import { api } from "../api/client";
import { useSession } from "../auth/use-session";
import { modelLabels } from "../conversations/model-labels";
import { useT } from "../i18n/I18nProvider";
import type { Model } from "../protocol/generated/api";

import { extension } from "./file-kind";
import { isSound } from "./sound";

/** The format behind an ending, where it has another name. */
const FORMATS: Record<string, string> = {
  oga: "ogg",
  opus: "ogg",
  m4b: "m4a",
  mpga: "mp3",
};
function format(name: string): string {
  const ending = extension(name);
  return FORMATS[ending] ?? ending;
}

/** Whether the model's protocol carries this kind of sound as it is; Messages carries none (LLM-C-033). */
function takes(model: Model, name: string): boolean {
  const kind = format(name);
  if (kind === "wav" || kind === "mp3")
    return model.protocol !== "anthropic_messages";
  return (
    model.protocol === "openai_responses" && (kind === "ogg" || kind === "m4a")
  );
}
const hears = (model: Model, name: string) =>
  model.hearing === true && takes(model, name);

/**
 * What becomes of an attached sound file the task's model can't hear, said before the message goes (WEB-U-770): what the
 * agent gets, and what to do. Nothing when the model hears every one, or when the models can't be read.
 */
export function SoundLine({
  names,
  route,
}: {
  /** The attached files' names. */
  names: readonly string[];
  /** The model the message goes to. */
  route: string;
}) {
  const t = useT();
  const admin = useSession(false).data?.role === "admin";
  // The pickers' own list, but read again whenever the person comes back: the switch may have been turned on in another tab.
  const models = useQuery({
    queryKey: ["models"],
    queryFn: ({ signal }) => api.models(signal),
    staleTime: 0,
    retry: false,
  }).data?.items;
  const model = models?.find((each) => each.name === route);
  const name = names.find(
    (each) => isSound(each) && model !== undefined && !hears(model, each),
  );
  if (!models || !model || name === undefined) return null;
  const labels = modelLabels(models, t);
  const label = labels.get(model.name) ?? model.name;
  if (model.hearing && model.protocol !== "anthropic_messages")
    return (
      <Line>
        {t("sound.kind", {
          model: label,
          kind: format(name).toUpperCase(),
        })}
      </Line>
    );
  const messages = model.protocol === "anthropic_messages";
  const others = models
    .filter((each) => hears(each, name))
    .map((each) => labels.get(each.name) ?? each.name);
  return (
    <Line>
      {t(messages ? "sound.messages" : "sound.notSet", { model: label })}{" "}
      {others.length > 0
        ? t("sound.choose", {
            models: new Intl.ListFormat(t.locale, {
              type: "disjunction",
            }).format(others),
          })
        : messages
          ? t("sound.ask")
          : admin
            ? null
            : t("sound.askSwitch")}
      {admin && !messages && (
        <>
          {" "}
          {/* A tab of its own: the text and its files stay in the box. */}
          <a
            href={`/settings/models/${encodeURIComponent(model.name)}#hearing`}
            target="_blank"
            rel="noopener"
          >
            {t("sound.open", { model: label })}
          </a>
        </>
      )}
    </Line>
  );
}

const Line = ({ children }: { children: ReactNode }) => (
  <p className="type-small composer-reason sound-line" role="status">
    {children}
  </p>
);
