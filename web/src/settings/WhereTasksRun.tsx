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

/** How often the page reads again while a build runs. */
const BUILD_POLL_MS = 5_000;

const names = (items: SandboxBackend["environments"]) =>
  items.map((item) => item.display_name).join(", ");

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
  // Here, not in the form: a save reads the choice again, which starts the form anew, and the word stays.
  const [notice, setNotice] = useState<string | null>(null);
  const read = useQuery({
    queryKey: SANDBOX_BACKEND_KEY,
    queryFn: ({ signal }) => api.sandboxBackend(signal),
    retry: false,
    // While a microVM file system builds, the page reads again until it is ready or failed.
    refetchInterval: (query) =>
      query.state.data?.environments.some((item) => item.rootfs === "building")
        ? BUILD_POLL_MS
        : false,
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
        // A newer choice read (another administrator's, after a conflict) starts the form again from it.
        <Choice
          key={read.data.version}
          api={api}
          current={read.data}
          notice={notice}
          onNotice={setNotice}
        />
      )}
    </PageSection>
  );
}

function Choice({
  api,
  current,
  notice,
  onNotice: setNotice,
}: {
  api: SandboxBackendApi;
  current: SandboxBackend;
  notice: string | null;
  onNotice: (notice: string | null) => void;
}) {
  const t = useT();
  const cache = useQueryClient();
  const name = useId();
  const [selected, setSelected] = useState<SandboxBackendName>(current.default);
  // What the open confirm saves: a backend, or `null` to follow the configuration; `undefined` while none is open.
  const [asking, setAsking] = useState<SandboxBackendName | null | undefined>(
    undefined,
  );
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<Error | null>(null);
  const [buildError, setBuildError] = useState(false);
  const readiness = (backend: SandboxBackendName) =>
    backend === "docker" ? current.docker : current.firecracker;
  const ready = readiness(selected).ready;
  const changed = selected !== current.default;
  async function save(target: SandboxBackendName | null) {
    setPending(true);
    setError(null);
    try {
      const saved = await api.putSandboxBackend(
        { default: target, version: current.version },
        newActionKey(),
      );
      setAsking(undefined);
      setNotice(
        t("environments.where.saved", { where: t(LABELS[saved.default]) }),
      );
      cache.setQueryData(SANDBOX_BACKEND_KEY, saved);
      // Choosing microVMs starts their builds after the answer: the next read shows them.
      void cache.invalidateQueries({ queryKey: SANDBOX_BACKEND_KEY });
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
  const building = current.environments.filter(
    (item) => item.rootfs === "building",
  );
  const failed = current.environments.filter(
    (item) => item.rootfs === "failed",
  );
  const waiting = current.environments.filter(
    (item) => !["ready", "building", "failed"].includes(item.rootfs),
  );
  async function build() {
    setBuildError(false);
    try {
      cache.setQueryData(SANDBOX_BACKEND_KEY, await api.buildRootfs());
    } catch {
      setBuildError(true);
    }
  }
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
      {microvm.ready && building.length > 0 && (
        <p className="type-small" role="status">
          {t("environments.where.building", { names: names(building) })}
        </p>
      )}
      {microvm.ready && failed.length > 0 && (
        <p className="type-small">
          {t("environments.where.buildFailed", { names: names(failed) })}
        </p>
      )}
      {microvm.ready && waiting.length > 0 && (
        <p className="type-small">
          {t("environments.where.rootfsWaiting", { names: names(waiting) })}
        </p>
      )}
      {microvm.ready && waiting.length + failed.length > 0 && (
        <div className="settings-controls">
          <Button variant="secondary" onClick={() => void build()}>
            {t("environments.where.build")}
          </Button>
        </div>
      )}
      {buildError && (
        <p className="type-small" role="alert">
          {t("environments.where.buildRefused")}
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
            setAsking(selected);
          }}
        >
          {t("environments.where.save")}
        </Button>
        {/* A saved choice overrides gateway.toml; this hands the choice back to it. */}
        {current.chosen !== null && (
          <Button
            variant="secondary"
            onClick={() => {
              setError(null);
              setAsking(null);
            }}
          >
            {t("environments.where.followConfiguration", {
              where: t(LABELS[current.configured]),
            })}
          </Button>
        )}
      </div>
      {asking !== undefined && (
        <ConfirmDialog
          title={t("environments.where.confirmTitle", {
            where: t(LABELS[asking ?? current.configured]),
          })}
          confirm={t("environments.where.save")}
          pending={pending}
          error={error}
          errorCopy={(failure) => t(refusal(failure))}
          onConfirm={() => void save(asking)}
          onClose={() => setAsking(undefined)}
        >
          <p>{t("environments.where.confirmBody")}</p>
        </ConfirmDialog>
      )}
    </div>
  );
}
