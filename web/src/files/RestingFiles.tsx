import { useT } from "../i18n/I18nProvider";
import { Button } from "../ui/Button";
import "./changes-catalogue";

/** Files the page may not read by itself, because that would start the task's sandbox: one press reads them (GW-I-660). */
export function RestingFiles({ onShow }: { onShow: () => void }) {
  const t = useT();
  return (
    <div className="files-state stack">
      <p className="type-small muted">{t("files.resting")}</p>
      <Button variant="secondary" onClick={onShow}>
        {t("files.restingShow")}
      </Button>
    </div>
  );
}
