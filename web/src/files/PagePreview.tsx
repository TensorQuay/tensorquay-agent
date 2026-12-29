"use client";

import { useQuery } from "@tanstack/react-query";
import { RotateCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { api } from "../api/client";
import { mintSitePass, siteGone } from "../api/previews";
import { useT } from "../i18n/I18nProvider";
import { formatSize } from "../i18n/message";
import { Button } from "../ui/Button";
import { Icon } from "../ui/Icon";

import "./changes-catalogue";
import { filesRetry } from "./file-errors";
import { heldPages, useFreezeWatch } from "./freeze-watch";
import { blockedHosts, readPage } from "./page-hosts";
import { type SiteReport, siteReportLine, siteReportPart } from "./site-report";

/** The hosts the offline line names before it counts the rest. */
const NAMED_HOSTS = 3;

/**
 * An agent's web page, framed from `/files/view`. The gateway's headers sandbox it (an opaque origin, no network, no
 * forms, popups or top-level navigation) even if the URL is opened on its own; the frame repeats the sandbox. Scripts
 * run, since a dashboard without them is blank: `allow-scripts` and nothing else, so they
 * never reach this page, the session or the API. Never add `allow-same-origin` (with `allow-scripts` the page could
 * lift its own sandbox), `allow-popups`, `allow-top-navigation`, `allow-forms`, `allow-modals` or `allow-downloads`.
 * A page over the preview limit isn't framed: the gateway would answer with an error, not the page.
 *
 * The frame is offline, so a page that loads from the internet says so on a row of its own under the bar, naming the
 * hosts as text (WEB-U-467); the bar stays as it is. They're read from the page's text: `text` when the panel has all
 * of it, else its download.
 *
 * A page is framed from its folder served as a site (WEB-U-470: "most sites have many files"): a short-lived pass's
 * address, so the page's own CSS, scripts, pictures, fonts and links load, and outside hosts as the install's network
 * setting allows; the line then names the hosts that setting blocks. Scripts run by default; Stop scripts reloads the
 * page without them. If the site can't be opened (the pass refused), the page is framed from the single-page view as
 * before, offline.
 *
 * A browser that runs the frame on the app's own thread (WebKit) stops the app while the page's script is busy. Once
 * the app sees its own ticks stop for about a second (freeze-watch.ts), the page is reloaded with its scripts off and
 * the panel says why, with Run scripts here and Open in a new tab (a tab of its own runs apart; the gateway's headers
 * keep it sandboxed there too). It opens that way again this session, until its scripts are run again or the file
 * changes, so only its first run can stop the app. Plan row 12; no browser is told apart by its name.
 */
export function PagePreview({
  conversationId,
  path,
  name,
  size,
  etag,
  limit,
  text,
}: {
  conversationId: string;
  path: string;
  name: string;
  size: number;
  etag: string;
  limit: number;
  /** The page's whole text, or null when the panel's preview of it was cut short or isn't text. */
  text: string | null;
}) {
  const t = useT();
  const framed = size <= limit;
  // Nothing to say while it's read, or if it can't be: the sandbox note stands.
  const read = useQuery({
    queryKey: ["pageRead", conversationId, path, etag],
    queryFn: async ({ signal }) => {
      const html =
        text ??
        (await (await api.fileBlob(conversationId, path, signal)).text());
      // Its hosts, and whether it runs any script of its own: a page with none says nothing about scripts (WEB-U-513).
      return readPage(html);
    },
    enabled: framed,
    staleTime: Infinity,
    // One more read after a failure (a dropped connection), so one bad moment doesn't hide the line for this version.
    retry: 1,
  }).data;
  const hosts = read?.hosts;
  // Unknown until the page is read: the sandbox note stands meanwhile.
  const scriptless = read?.scripts === false;
  // The page's folder as a site; until it answers, nothing is framed (no flash of the offline view). The pass lives 15
  // minutes from its last use; it's minted again after 10.
  const slash = path.lastIndexOf("/");
  const folder = slash < 0 ? "" : path.slice(0, slash);
  const site = useQuery({
    queryKey: ["sitePass", conversationId, folder],
    queryFn: ({ signal }) => mintSitePass(api, conversationId, folder, signal),
    enabled: framed,
    staleTime: 10 * 60 * 1000,
    ...filesRetry,
    // A refused pass stays refused for this view: Expand's second frame falls back at once instead of asking again.
    retryOnMount: false,
  });
  // Each reload is a new frame, so the page starts again from the file as it is now.
  const [load, setLoad] = useState(0);
  // A page that held the app before (this version, this session) opens with its scripts off and says why.
  const [froze, setFroze] = useState<number | null>(() =>
    heldPages.get(conversationId, path, etag),
  );
  const [scripts, setScripts] = useState(froze === null);
  const runScripts = (on: boolean) => {
    setScripts(on);
    setFroze(null);
    if (on) heldPages.forget(conversationId, path, etag);
  };
  // A frame loads once; a second load is the page leaving itself (a link followed, which the sandbox blocks, so the
  // frame goes blank): say so, with Reload (a pass over the pages before 17.0; WEB-U-254). Counted per frame.
  const [loads, setLoads] = useState({ frame: "", count: 0 });
  const frame = `${etag}-${load}-${scripts ? "run" : "stop"}`;
  const served = site.data;
  // In the site, a link to another of its pages is followed in the frame; only the single-page view is left blank.
  const left = !served && loads.frame === frame && loads.count > 1;
  const named = (list: readonly string[], beyond = 0) => {
    const more = Math.max(0, list.length - NAMED_HOSTS) + beyond;
    return new Intl.ListFormat(t.locale, { type: "conjunction" }).format([
      ...list.slice(0, NAMED_HOSTS),
      ...(more > 0 ? [t("files.pageHostsMore", { count: more })] : []),
    ]);
  };
  // What the page reported it couldn't load (the gateway's reporter, 18.1): only from this frame, whose origin is
  // opaque, and only for this frame; a reload, Stop scripts or another page starts again with nothing said.
  const frameRef = useRef<HTMLIFrameElement>(null);
  const [report, setReport] = useState<{ frame: string } & SiteReport>({
    frame: "",
  });
  useEffect(() => {
    if (!served) return;
    const listen = (event: MessageEvent) => {
      const source = frameRef.current?.contentWindow;
      if (!source || event.source !== source || event.origin !== "null") return;
      const part = siteReportPart(event.data);
      if (!part) return;
      setReport((was) => ({
        ...(was.frame === frame ? was : { frame }),
        ...part,
      }));
    };
    window.addEventListener("message", listen);
    return () => window.removeEventListener("message", listen);
  }, [served, frame]);
  const said: SiteReport = served && report.frame === frame ? report : {};
  const line = siteReportLine(said);
  // What the browser refused, not every address a script holds: React's error texts name sites it never asks (WEB-U-748).
  // With scripts stopped the last run's report stays: its refused pictures and styles are still missing, and nothing can
  // say so any more. A link followed to another page of the site keeps the first page's names too.
  const refused = scripts
    ? said.blocked
    : served && report.frame.startsWith(`${etag}-`)
      ? report.blocked
      : undefined;
  const blocked =
    served?.network && refused
      ? blockedHosts(refused.paths, served.network)
      : [];
  const file = path
    .slice(slash + 1)
    .split("/")
    .map(encodeURIComponent)
    .join("/");
  const src = served
    ? `${served.url}${file}`
    : site.isError
      ? api.viewUrl(conversationId, path)
      : null;
  // A pass is forgotten when it ends unused and when the server restarts: a link in the page then opens the server's
  // error. So the address is asked for after each load and at Reload, and once it is gone a new pass is taken and the
  // page shown from it (WEB-U-860); not at every reload, as a task has eight at most. `lost`: a new pass that didn't
  // answer either, since the page itself is gone; no other is taken for it.
  const lost = useRef<string | null>(null);
  const asking = useRef<Promise<boolean> | null>(null);
  const renew = async () => {
    const ask = async () => {
      if (!served) return false;
      if (!(await siteGone(`${served.url}${file}`))) {
        lost.current = null;
        return false;
      }
      if (lost.current === served.url) return false;
      const { data } = await site.refetch();
      if (!data || data.url === served.url) return false;
      if (await siteGone(`${data.url}${file}`)) lost.current = data.url;
      return true;
    };
    asking.current ??= ask().finally(() => {
      asking.current = null;
    });
    if (await asking.current) setLoad((was) => was + 1);
  };
  // Watched only while a frame with scripts is shown: a page known to run none can't hold the app.
  useFreezeWatch(framed && src !== null && scripts && !scriptless, (ms) => {
    const seconds = Math.max(1, Math.round(ms / 1000));
    setScripts(false);
    setFroze(seconds);
    heldPages.set(conversationId, path, etag, seconds);
  });
  if (!framed)
    return (
      <p className="type-small muted files-state">
        {t("files.pageTooLarge", {
          size: formatSize(size, t.locale),
          limit: formatSize(limit, t.locale),
        })}
      </p>
    );
  return (
    <div className="file-kind stack">
      <div className="file-kind-bar">
        {!scriptless && (
          <>
            <span className="type-small muted">
              {t(scripts ? "files.pageSandboxed" : "files.pageScriptsStopped")}
            </span>
            <Button variant="ghost" onClick={() => runScripts(!scripts)}>
              {t(scripts ? "files.stopScripts" : "files.runScripts")}
            </Button>
          </>
        )}
        <Button
          variant="ghost"
          onClick={() => {
            setLoad((was) => was + 1);
            void renew();
          }}
        >
          <Icon glyph={RotateCw} size={16} />
          {t("files.reload")}
        </Button>
      </div>
      {froze !== null && src && (
        <div className="file-page-froze stack" role="status">
          <p className="type-small">
            {t("files.pageFroze", { seconds: froze })}
          </p>
          <div className="file-kind-bar">
            <Button variant="ghost" onClick={() => runScripts(true)}>
              {t("files.runScriptsHere")}
            </Button>
            <a
              className="type-small"
              href={src}
              target="_blank"
              rel="noopener noreferrer"
              aria-label={t("files.openPageInTab", { name })}
            >
              {t("files.openInTab")}
            </a>
          </div>
        </div>
      )}
      {!served && site.isError && hosts && hosts.length > 0 && (
        <p className="type-small muted">
          {t("files.pageOffline", { hosts: named(hosts) })}
        </p>
      )}
      {line === "empty" && (
        <p className="type-small muted" role="status">
          {t("files.siteEmpty")}
        </p>
      )}
      {left && (
        <p className="type-small muted" role="status">
          {t("files.pageLeft")}
        </p>
      )}
      {/* Framed once its address is known: a frame without one would load a blank page first and count it. */}
      {src && (
        <iframe
          key={frame}
          ref={frameRef}
          className="file-page"
          title={t("files.pageFrame", { name })}
          src={src}
          sandbox={scripts ? "allow-scripts" : ""}
          referrerPolicy="no-referrer"
          onLoad={() => {
            setLoads((was) => ({
              frame,
              count: was.frame === frame ? was.count + 1 : 1,
            }));
            void renew();
          }}
        />
      )}
      {/* Under the page: these come while the person looks at it, and must not push it down; the frame gives them their
          room (WEB-E2E-243). A page that drew nothing is told above it: nothing there can jump. */}
      {blocked.length > 0 && (
        <p className="type-small muted">
          {t("files.siteBlocked", { hosts: named(blocked, refused?.more) })}
        </p>
      )}
      {line === "root" && said.root && (
        <p className="type-small muted" role="status">
          {said.root.paths.length > 0
            ? t("files.siteRootPaths", {
                paths: named(said.root.paths, said.root.more),
              })
            : t("files.siteRootPathsUnnamed")}
        </p>
      )}
      {line === "missing" && said.missing && (
        <p className="type-small muted" role="status">
          {t("files.siteMissing", {
            paths: named(said.missing.paths, said.missing.more),
          })}
        </p>
      )}
    </div>
  );
}
