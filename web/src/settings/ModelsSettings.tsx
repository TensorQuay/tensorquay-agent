"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { newActionKey } from "../api/action-key";
import { ApiError } from "../api/error";
import { useT } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/translate";
import type { User } from "../protocol/generated/api";
import { Button } from "../ui/Button";
import { CellNote } from "../ui/CellNote";
import { ConfirmDialog } from "../ui/ConfirmDialog";
import { Skeleton } from "../ui/Skeleton";
import { TableScroll } from "../ui/TableScroll";

import type { RouteItem, RoutesApi } from "./admin/routes";
import { LoadFailure } from "./LoadFailure";
import { routeLabel } from "./route-label";
import { localRoute } from "./route-local";
import { RouteCheck } from "./RouteCheck";
import type { Preset } from "./RouteForm";
import {
  ROUTE_CHECK_NEXT_KEY,
  ROUTE_NOTICE_KEY,
  ROUTE_OPEN_KEY,
  ROUTES_KEY,
  type RouteOpening,
} from "./RoutePage";
import { RowMenu } from "./RowMenu";
import { keyName } from "./secret-copy";
import { useReadFailed } from "./use-read-failed";

const KEY = ROUTES_KEY;
const LIST = "/settings/models";
/** The open dialog: check or delete one route. Add and Edit open the route's own page (WEB-U-115). */
type Open =
  { remove: RouteItem } | { check: RouteItem; autoRun?: boolean } | null;
const PROTOCOLS: Readonly<Record<RouteItem["protocol"], MessageKey>> = {
  openai_chat: "models.protocolChat",
  openai_responses: "models.protocolResponses",
  anthropic_messages: "models.protocolMessages",
};
/** A route probe's result as a badge; a route never checked shows none. */
const PROBES: Readonly<
  Record<RouteItem["probe"]["state"], [MessageKey, string] | null>
> = {
  verified: ["models.probeVerified", "ok"],
  failed: ["models.probeFailed", "danger"],
  stale: ["models.probeStale", "warn"],
  never: null,
};
const SOURCES: Readonly<Record<string, MessageKey>> = {
  current: "models.fromSeed",
  removed: "models.seedRemoved",
  none: "models.addedHere",
};

/** Model routes for administrators (FR-4, FR-22, ADR-0028): list, add, edit, delete and export. */
export function ModelsSettings({ me, api }: { me: User; api: RoutesApi }) {
  const t = useT();
  if (me.role !== "admin")
    return <p className="muted">{t("models.adminsOnly")}</p>;
  return <Models api={api} />;
}

/** A check goes by the route as the list has it now: one opened right after a save began with the route before it (WEB-U-965). */
function current(open: Open, items: readonly RouteItem[]): Open {
  if (!open || !("check" in open)) return open;
  const now = items.find((item) => item.name === open.check.name);
  return now ? { ...open, check: now } : open;
}

function Models({ api }: { api: RoutesApi }) {
  const t = useT();
  const cache = useQueryClient();
  const list = useQuery({
    queryKey: KEY,
    queryFn: ({ signal }) => api.routes(signal),
    retry: false,
  });
  const router = useRouter();
  // What a route's page just did, said here once it sent the administrator back.
  const [notice, setNotice] = useState<string | null>(
    () => cache.getQueryData<string>(ROUTE_NOTICE_KEY) ?? null,
  );
  // A route just added, or edited to ask its server another way, which the notice offers to check.
  const [checkNext, setCheckNext] = useState<string | null>(
    () => cache.getQueryData<string>(ROUTE_CHECK_NEXT_KEY) ?? null,
  );
  useEffect(() => {
    cache.removeQueries({ queryKey: ROUTE_NOTICE_KEY, exact: true });
    cache.removeQueries({ queryKey: ROUTE_CHECK_NEXT_KEY, exact: true });
  }, [cache]);
  const [dialog, setDialog] = useState<Open>(null);
  // New task's notice of a failing route links here with ?check=<route> (WEB-U-559): read from the address once, at the
  // first render; once the list has loaded, that route's check is open and runs, until it is closed or another dialog
  // opens. The address goes back to the list's own at once.
  const [asked, setAsked] = useState<string | null>(() =>
    typeof window === "undefined"
      ? null
      : new URLSearchParams(window.location.search).get("check"),
  );
  useEffect(() => {
    if (asked !== null) window.history.replaceState(null, "", LIST);
  }, [asked]);
  /** Opens a route's page, asked to open ready for something (Paste key, a check's suggestion). */
  const openPage = (opening: RouteOpening) => {
    cache.setQueryData(ROUTE_OPEN_KEY, opening);
    router.push(`${LIST}/${encodeURIComponent(opening.name)}`);
  };
  const open = (next: Open) => {
    setNotice(null);
    setCheckNext(null);
    setAsked(null);
    setDialog(next);
  };
  const askedItem =
    asked && list.data
      ? list.data.items.find((route) => route.name === asked)
      : undefined;
  const shown: Open =
    dialog ?? (askedItem ? { check: askedItem, autoRun: true } : null);
  const failed = useReadFailed(list, shown !== null);
  if (list.isPending) return <Skeleton label={t("models.loading")} />;
  if (list.isLoadingError || failed)
    return (
      <LoadFailure
        message={t("models.failed")}
        onRetry={() => void list.refetch()}
      />
    );
  const items = list.data.items;
  const added = checkNext
    ? items.find((item) => item.name === checkNext)
    : undefined;
  return (
    <div className="stack">
      <p className="type-small muted">{t("models.intro")}</p>
      <div className="settings-controls">
        <Link href={`${LIST}/new`} className="button" data-variant="primary">
          {t("models.add")}
        </Link>
        <a
          className="button"
          data-variant="secondary"
          href={api.exportUrl()}
          download
          aria-describedby="models-export-hint"
        >
          {t("models.export")}
        </a>
      </div>
      {/* What the download is for, so it isn't taken for a step. */}
      <p id="models-export-hint" className="type-small muted">
        {t("models.exportHint")}
      </p>
      {notice && (
        <div className="stack">
          <p className="type-small" role="status">
            {notice}
          </p>
          {added && (
            <div>
              <Button
                variant="secondary"
                onClick={() => open({ check: added })}
              >
                {t("models.checkNow", { name: routeLabel(added) })}
              </Button>
            </div>
          )}
        </div>
      )}
      <RouteTable
        items={items}
        onPaste={(item) => openPage({ name: item.name, paste: true })}
        onCheck={(item) => open({ check: item })}
        onOpenCheck={(item) => open({ check: item, autoRun: true })}
        onDelete={(item) => open({ remove: item })}
      />
      <RouteDialogs
        api={api}
        dialog={current(shown, items)}
        onClose={() => {
          setAsked(null);
          setDialog(null);
        }}
        onSuggest={(item, preset) => openPage({ name: item.name, preset })}
        onChecked={() => void cache.invalidateQueries({ queryKey: KEY })}
        onChanged={(copy) => {
          setDialog(null);
          setNotice(copy);
          void cache.invalidateQueries({ queryKey: KEY });
        }}
      />
    </div>
  );
}

/** The open add, edit or delete dialog; each reports its outcome as the notice to show. */
function RouteDialogs({
  api,
  dialog,
  onClose,
  onSuggest,
  onChecked,
  onChanged,
}: {
  api: RoutesApi;
  dialog: Open;
  onClose: () => void;
  onSuggest: (item: RouteItem, preset: Preset) => void;
  /** A route's check finished: its listed state changed. */
  onChecked: () => void;
  onChanged: (copy: string) => void;
}) {
  const t = useT();
  return (
    <>
      {dialog && "check" in dialog && (
        <RouteCheck
          name={dialog.check.name}
          label={routeLabel(dialog.check)}
          local={localRoute(dialog.check)}
          maxOutput={dialog.check.max_output}
          contextWindow={dialog.check.context_window}
          address={dialog.check.base_url}
          protocol={dialog.check.protocol}
          caching={dialog.check}
          keyless={dialog.check.auth.kind === "none"}
          api={api}
          onClose={onClose}
          onChecked={onChecked}
          onSuggest={(preset) => onSuggest(dialog.check, preset)}
          autoRun={dialog.autoRun ?? false}
          lastCheck={dialog.check.probe}
          version={dialog.check.version}
        />
      )}
      {dialog && "remove" in dialog && (
        <DeleteRoute
          item={dialog.remove}
          api={api}
          onClose={onClose}
          onDeleted={() =>
            onChanged(t("models.deleted", { name: routeLabel(dialog.remove) }))
          }
        />
      )}
    </>
  );
}
/** A route as the page names it, to the eye and to a screen reader alike: its display name, or its name (§10). */
export { routeLabel } from "./route-label";

type RowActions = {
  /** Opens the route's form with Paste key ready: its pasted key was scrubbed at upgrade (key_ref_invalid). */
  onPaste: (item: RouteItem) => void;
  onCheck: (item: RouteItem) => void;
  /** A failing route's badge: opens its check and runs it, so the reason is one click away (WEB-U-559). */
  onOpenCheck: (item: RouteItem) => void;
  onDelete: (item: RouteItem) => void;
};

function RouteTable({
  items,
  ...actions
}: { items: RouteItem[] } & RowActions) {
  const t = useT();
  if (items.length === 0) return <p className="muted">{t("models.empty")}</p>;
  // On a page-made installation every row would say "Added here" and "Chat Completions", so Source shows once any route
  // comes from the configuration file (the list is the only place that says so, "No longer in the configuration file"
  // included), and the protocol once the routes differ in it; the route's form still names its protocol (WEB-U-301).
  const shown: Shown = {
    source: items.some((item) => item.seed),
    protocol: new Set(items.map((item) => item.protocol)).size > 1,
  };
  return (
    <TableScroll label={t("models.list")}>
      <table className="data-table models-table" aria-label={t("models.list")}>
        <thead className="type-label">
          <tr>
            <th scope="col">{t("models.route")}</th>
            <th scope="col">{t("models.model")}</th>
            <th scope="col">{t("models.key")}</th>
            <th scope="col">
              <span className="sr-only">{t("common.actions")}</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {items.map((item) => (
            <RouteRow
              key={item.name}
              item={item}
              shown={shown}
              // The routes that fall back to it, by what the page calls them.
              fallbackOf={item.fallback_of.map((name) => {
                const other = items.find((route) => route.name === name);
                return other ? routeLabel(other) : name;
              })}
              {...actions}
            />
          ))}
        </tbody>
      </table>
    </TableScroll>
  );
}

/** The list's columns and lines shown only when the routes differ in them. */
type Shown = { source: boolean; protocol: boolean };

function RouteRow({
  item,
  shown,
  fallbackOf,
  onCheck,
  onOpenCheck,
  onDelete,
  onPaste,
}: {
  item: RouteItem;
  shown: Shown;
  fallbackOf: readonly string[];
} & RowActions) {
  const t = useT();
  const blocked = item.fallback_of.length > 0;
  return (
    <tr>
      <td>
        {/* The display name only (UI-GUIDELINES §10); the route's own name stands in when there is none. */}
        <div className="stack route-name">
          <div className="data-name" title={routeLabel(item)}>
            <span>{routeLabel(item)}</span>
          </div>
          {/* One muted line (17.3): what the route is for, then where it came from, as Connectors and Environments
              say theirs; the source only where some route comes from the configuration file (WEB-U-301). */}
          {(item.description || shown.source) && (
            <CellNote>
              {[
                item.description,
                shown.source
                  ? t(SOURCES[item.seed ?? "none"] ?? "models.addedHere")
                  : null,
              ]
                .filter(Boolean)
                .join(" · ")}
            </CellNote>
          )}
        </div>
      </td>
      <td>
        <div className="stack route-name">
          {/* The id has its own line, whole (it wraps, never "…"), and its pill under it: a long language's wider menu
              never cuts the one column a person reads here (WEB-E2E-144, the first hour's finding 5). */}
          <span className="route-model">{item.model}</span>
          <ProbeBadge
            probe={item.probe}
            label={routeLabel(item)}
            onOpen={() => onOpenCheck(item)}
          />
          {shown.protocol && <CellNote>{t(PROTOCOLS[item.protocol])}</CellNote>}
        </div>
      </td>
      <td className="secret-changed">
        {item.auth.kind === "none" ? (
          <span className="muted">{t("models.noKey")}</span>
        ) : item.key_ref_invalid ? (
          <span className="status-pill type-label" data-tone="warn">
            {t("models.keyNeeded")}
          </span>
        ) : item.key_missing ? (
          <span className="stack route-name">
            <span className="status-pill type-label" data-tone="warn">
              {t("models.keyMissing")}
            </span>
            <CellNote href="/settings/keys/shared">
              {t("models.addKey")}
            </CellNote>
          </span>
        ) : (
          // The key's name, as Keys › Shared shows it: one line, never broken inside it; a long one shortens, and the full
          // reference is on hover (WEB-U-181: `secrets/` is the configuration's notation, not part of the name).
          <code
            className="type-code secret-ref-line"
            title={item.key_ref ?? undefined}
          >
            {item.key_ref ? keyName(item.key_ref) : null}
          </code>
        )}
      </td>
      <td className="data-cell-action">
        {/* Edit in the table; on a phone card the whole card (the 17.2 review's finding 18): the stylesheet stretches
            it over the card and hides its word, its name still read. */}
        <Link
          href={`${LIST}/${encodeURIComponent(item.name)}`}
          className="button route-open"
          data-variant="ghost"
          aria-label={t("models.editName", { name: routeLabel(item) })}
        >
          <span className="route-open-word">{t("models.edit")}</span>
        </Link>
        <RowMenu
          label={t("models.more", { name: routeLabel(item) })}
          actions={[
            {
              id: "check",
              label: t("models.check"),
              name: t("models.checkName", { name: routeLabel(item) }),
              onSelect: () => onCheck(item),
            },
            ...(item.key_ref_invalid
              ? [
                  {
                    id: "paste",
                    label: t("models.pasteKey"),
                    name: t("models.pasteKeyFor", { name: routeLabel(item) }),
                    onSelect: () => onPaste(item),
                  },
                ]
              : []),
            {
              id: "delete",
              label: t("models.delete"),
              name: t("models.deleteName", { name: routeLabel(item) }),
              danger: true,
              unavailable: blocked
                ? t("models.deleteBlocked", {
                    names: fallbackOf.join(", "),
                  })
                : undefined,
              onSelect: () => onDelete(item),
            },
          ]}
        />
      </td>
    </tr>
  );
}

/** What a delete leaves without a model: only the lines that apply. It warns; every one of them can take another model. */
function WhoUses({ name, api }: { name: string; api: RoutesApi }) {
  const t = useT();
  const { data, isError } = useQuery({
    queryKey: ["route-uses", name],
    queryFn: ({ signal }) => api.uses(name, signal),
    // Read each time the question is asked, and never held against the delete.
    staleTime: 0,
    gcTime: 0,
    retry: false,
  });
  if (isError) return <p>{t("models.usesUnread")}</p>;
  if (!data) return <Skeleton label={t("skeleton.loading")} />;
  const names = new Intl.ListFormat(t.locale, { type: "conjunction" }).format(
    data.profiles,
  );
  const lines = [
    data.conversations > 0 &&
      t("models.usesTasks", {
        count: data.conversations,
        recent: data.recent_conversations,
      }),
    data.watching > 0 && t("models.usesWatching", { count: data.watching }),
    names && t("models.usesProfiles", { names }),
    data.personal_profiles > 0 &&
      t("models.usesPersonal", { count: data.personal_profiles }),
    data.helpers && t("models.usesHelpers"),
  ].filter((line) => typeof line === "string" && line !== "");
  return (lines.length ? lines : [t("models.usesNone")]).map((line) => (
    <p key={String(line)}>{line}</p>
  ));
}

function DeleteRoute({
  item,
  api,
  onDeleted,
  onClose,
}: {
  item: RouteItem;
  api: RoutesApi;
  onDeleted: () => void;
  onClose: () => void;
}) {
  const t = useT();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<Error | null>(null);
  async function remove() {
    setPending(true);
    try {
      await api.deleteRoute(item.name, item.version, newActionKey());
      onDeleted();
    } catch (failure) {
      setError(failure instanceof Error ? failure : new Error("delete failed"));
    } finally {
      setPending(false);
    }
  }
  const copy = (refusal: Error): MessageKey =>
    refusal instanceof ApiError && refusal.code === "route_is_fallback"
      ? "models.isFallback"
      : refusal instanceof ApiError && refusal.code === "conflict"
        ? "models.conflictDelete"
        : "models.saveFailed";
  return (
    <ConfirmDialog
      title={t("models.deleteTitle", { name: routeLabel(item) })}
      confirm={t("models.deleteConfirm")}
      pending={pending}
      error={error}
      errorCopy={(refusal) => t(copy(refusal))}
      onConfirm={() => void remove()}
      onClose={onClose}
    >
      <WhoUses name={item.name} api={api} />
      {/* A route from the configuration file stays deleted (admin guide, Files and the settings pages). */}
      {item.seed === "current" && <p>{t("models.deleteSeeded")}</p>}
    </ConfirmDialog>
  );
}

function ProbeBadge({
  probe,
  label,
  onOpen,
}: {
  probe: RouteItem["probe"];
  label: string;
  onOpen: () => void;
}) {
  const t = useT();
  const badge = PROBES[probe.state];
  if (!badge) return null;
  // A failed check's pill opens the check and runs it: its reason was three clicks away (⋯, Check, Run check), and a
  // newcomer with a local server at localhost never found it (the GA check of 18.3.2, 2 Dec 2026; WEB-U-559).
  if (probe.state === "failed")
    return (
      <button
        type="button"
        className="status-pill status-pill-action type-label"
        data-tone={badge[1]}
        aria-label={t("models.probeFailedOpen", { name: label })}
        onClick={onOpen}
      >
        {t(badge[0])}
      </button>
    );
  return (
    <span className="status-pill type-label" data-tone={badge[1]}>
      {t(badge[0])}
    </span>
  );
}
