import { useT } from "../i18n/I18nProvider";

import type { EnvironmentItem } from "./admin/templates";

/**
 * An environment whose microVM disk image isn't built (`rootfs_missing`): what that means for people, that the gateway
 * builds it by itself, and what to do then. It never names "Build them now": that builds only what is missing for
 * environments people can pick, and a refused one isn't among them.
 */
export function EnvironmentRootfsMissing({ item }: { item: EnvironmentItem }) {
  const t = useT();
  return (
    <p className="type-small">
      {t("environments.rootfsMissingLine", { name: item.display_name })}
    </p>
  );
}
