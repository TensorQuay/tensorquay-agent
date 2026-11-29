"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";

import { newActionKey } from "../api/action-key";
import { ApiError } from "../api/error";
import { useT } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/translate";
import { Button } from "../ui/Button";
import { CheckRow } from "../ui/CheckRow";
import { ConfirmDialog } from "../ui/ConfirmDialog";
import { Skeleton } from "../ui/Skeleton";

import {
  SANDBOX_BACKEND_KEY,
  type SandboxBackend,
  type SandboxBackendApi,
  type SandboxBackendName,
} from "./admin/templates";
import { LoadFailure } from "./LoadFailure";
import { PageSection } from "./SettingsPage";

type Reason = NonNullable<SandboxBackend["firecracker"]["reason"]>;

/** Why microVMs can't start here, in words with what to do (ADR-0006's amendment of 29 Nov 2026). */
const MICROVM_REASONS: Record<Reason, MessageKey> = {
  not_configured: "environments.where.notConfigured",
  not_running: "environments.where.notRunning",
  kvm: "environments.where.kvm",
  vmm_image: "environments.where.vmmImage",
  kernel: "environments.where.kernel",
  tun: "environments.where.tun",
  network: "environments.where.network",
  storage: "environments.where.storage",
  engine: "environments.where.engine",
  settings: "environments.where.settings",
  other: "environments.where.notRunning",
};

const LABELS: Record<SandboxBackendName, MessageKey> = {
  docker: "environments.where.docker",
  firecracker: "environments.where.microvm",
};

/** The gateway's refusal of a save as one sentence. */
function refusal(error: Error): MessageKey {
  if (error instanceof ApiError && error.code === "conflict")
    return "environments.where.conflict";
  if (error instanceof ApiError && error.code === "backend_not_ready")
    return "environments.where.notReadyAnyMore";
  return "environments.where.saveFailed";
}

/**
 * "Where tasks run" on Settings › Environments (ADR-0006's amendment of 29 Nov 2026): Docker containers or microVMs
 * for new workspaces, whether this computer is ready for each, and what stays as it is. Each workspace keeps the
 * backend it was made with; a Desktop's is always a Docker one.
 */
export function WhereTasksRun({ api }: { api: SandboxBackendApi }) {
  const t = useT();
  const read = useQuery({
    queryKey: SANDBOX_BACKEND_KEY,
    queryFn: ({ signal }) => api.sandboxBackend(signal),
    retry: false,
  });
  return (
    <PageSection title={t("environments.where.title")}>
      {read.isPending ? (
        <Skeleton label={t("environments.where.loading")} />
      ) : read.isError ? (
        <LoadFailure
          message={t("environments.where.failed")}
          onRetry={() => void read.refetch()}
        />
      ) : (
        <Choice api={api} current={read.data} />
      )}
    </PageSection>
  );
}

function Choice({
  api,
  current,
}: {
  api: SandboxBackendApi;
  current: SandboxBackend;
}) {
  const t = useT();
  const cache = useQueryClient();
  const name = useId();
  const [selected, setSelected] = useState<SandboxBackendName>(current.default);
  const [asking, setAsking] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<Error | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const readiness = (backend: SandboxBackendName) =>
    backend === "docker" ? current.docker : current.firecracker;
  const ready = readiness(selected).ready;
  const changed = selected !== current.default;
  async function save() {
    setPending(true);
    setError(null);
    try {
      const saved = await api.putSandboxBackend(
        { default: selected, version: current.version },
        newActionKey(),
      );
      cache.setQueryData(SANDBOX_BACKEND_KEY, saved);
      setAsking(false);
      setNotice(
        t("environments.where.saved", { where: t(LABELS[saved.default]) }),
      );
    } catch (failure) {
      const refused = failure instanceof Error ? failure : new Error("refused");
      setError(refused);
      // A newer choice or readiness is read again, so the page shows what is true now.
      if (refused instanceof ApiError && refused.status === 409)
        void cache.invalidateQueries({ queryKey: SANDBOX_BACKEND_KEY });
    } finally {
      setPending(false);
    }
  }
  const microvm = current.firecracker;
  const waiting = current.environments.filter(
    (item) => item.rootfs !== "ready",
  );
  return (
    <div className="stack">
      <p className="type-small muted">{t("environments.where.intro")}</p>
      <fieldset
        className="route-group radio-options"
        role="radiogroup"
        aria-label={t("environments.where.title")}
      >
        {(["docker", "firecracker"] as const).map((backend) => (
          <CheckRow
            key={backend}
            type="radio"
            className="type-small"
            name={name}
            checked={selected === backend}
            onChange={() => {
              setSelected(backend);
              setNotice(null);
            }}
            label={t(LABELS[backend])}
          />
        ))}
      </fieldset>
      <p className="type-small" role="status">
        {microvm.ready
          ? t("environments.where.microvmReady")
          : t(MICROVM_REASONS[microvm.reason ?? "other"])}
      </p>
      {!current.docker.ready && (
        <p className="type-small">{t("environments.where.dockerNotRunning")}</p>
      )}
      {microvm.ready && waiting.length > 0 && (
        <p className="type-small">
          {t("environments.where.rootfsWaiting", {
            names: waiting.map((item) => item.display_name).join(", "),
          })}
        </p>
      )}
      <p className="type-small muted">
        {t("environments.where.counts", {
          docker: current.workspaces.docker,
          microvm: current.workspaces.firecracker,
        })}
      </p>
      <p className="type-small muted">{t("environments.where.desktop")}</p>
      {notice && (
        <p className="type-small" role="status">
          {notice}
        </p>
      )}
      <div className="settings-controls">
        <Button
          variant="primary"
          disabled={!changed || !ready}
          onClick={() => {
            setError(null);
            setAsking(true);
          }}
        >
          {t("environments.where.save")}
        </Button>
      </div>
      {asking && (
        <ConfirmDialog
          title={t("environments.where.confirmTitle", {
            where: t(LABELS[selected]),
          })}
          confirm={t("environments.where.save")}
          pending={pending}
          error={error}
          errorCopy={(failure) => t(refusal(failure))}
          onConfirm={() => void save()}
          onClose={() => setAsking(false)}
        >
          <p>{t("environments.where.confirmBody")}</p>
        </ConfirmDialog>
      )}
    </div>
  );
}
