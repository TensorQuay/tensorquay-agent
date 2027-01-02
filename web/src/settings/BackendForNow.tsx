"use client";

import { useQuery } from "@tanstack/react-query";
import Link from "next/link";

import { useT } from "../i18n/I18nProvider";

import {
  SANDBOX_BACKEND_KEY,
  type SandboxBackend,
  type SandboxBackendApi,
} from "./admin/templates";

/** As the page's other readings, while it is open. */
const REFRESH_MS = 30_000;

/**
 * Where microVMs are wanted, but new workspaces go to Docker, and stay there: microVMs can't start here, or an
 * environment's build failed, with the way to where both are said and mended (WEB-U-912). Nothing while a build runs, for which tasks wait.
 */
export function BackendForNow({ api }: { api: SandboxBackendApi }) {
  const read = useQuery({
    queryKey: SANDBOX_BACKEND_KEY,
    queryFn: ({ signal }) => api.sandboxBackend(signal),
    retry: false,
    refetchInterval: REFRESH_MS,
  });
  const t = useT();
  if (!read.data || !inDockerForNow(read.data)) return null;
  return (
    <>
      <BackendForNowLine current={read.data} />
      <p>
        <Link href="/settings/environments" className="callout-link">
          {t("health.openEnvironments")}
        </Link>
      </p>
    </>
  );
}

const failedBuilds = ({ environments }: SandboxBackend) =>
  environments.filter((item) => item.rootfs === "failed");

const inDockerForNow = (current: SandboxBackend) =>
  current.default === "firecracker" &&
  current.docker.ready &&
  (!current.firecracker.ready || failedBuilds(current).length > 0);

/** The same sentence where the choice has been read already. */
export function BackendForNowLine({ current }: { current: SandboxBackend }) {
  const t = useT();
  if (!inDockerForNow(current)) return null;
  const failed = failedBuilds(current);
  return (
    <p role="status" className="type-body status-verdict-line" data-tone="warn">
      {current.firecracker.ready
        ? t("environments.where.dockerForNowFailed", {
            names: failed.map((item) => item.display_name).join(", "),
          })
        : t("environments.where.dockerForNow")}
    </p>
  );
}
