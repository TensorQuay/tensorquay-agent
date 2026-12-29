import { modelLabels } from "../conversations/model-labels";
import { useModels } from "../conversations/use-models";
import { useT } from "../i18n/I18nProvider";

/**
 * The line of a run that went on with another model (ADR-0025), with both models named as the picker names them; the
 * event carries the routes' own names, which only an administrator chose (UI-GUIDELINES §10). A model that is gone since
 * keeps the name it was recorded with. It loads with the first such line, off the task page's first scripts.
 */
export function SwitchedModel({ from, to }: { from: string; to: string }) {
  const t = useT();
  const models = useModels();
  // Nothing for the moment the list is on its way, rather than a name that changes under the reader.
  if (models.isPending) return null;
  const labels = modelLabels(models.data?.items ?? [], t);
  return t("notice.routeFallback", {
    from: labels.get(from) ?? from,
    to: labels.get(to) ?? to,
  });
}
