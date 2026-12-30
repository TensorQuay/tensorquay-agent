import type { SandboxBackend } from "./admin/templates";

type Read = {
  ready: boolean;
  checks: Record<string, boolean>;
  sandbox: { backend: string };
  templates: { default: string | null };
};

/**
 * The readiness detail, with whether the only thing missing is a file system that the gateway is building: after an
 * upgrade on microVMs new tasks wait for it and start by themselves, so nothing is broken and nobody has to act
 * (WEB-U-915). Read in turn, and the checks once more where no build runs any longer, so the two answers are never of
 * different moments.
 */
export async function readinessNow<T extends Read>(
  readiness: () => Promise<T>,
  sandboxBackend?: () => Promise<SandboxBackend>,
): Promise<T & { preparing: boolean }> {
  const read = await readiness();
  if (!sandboxBackend || !onlyTheImage(read))
    return { ...read, preparing: false };
  // Without this answer the checks stand as they are.
  const environments = (await sandboxBackend().catch(() => null))?.environments;
  const rootfs = environments?.find(
    ({ name }) => name === read.templates.default,
  )?.rootfs;
  // The image checked is the configuration's, which needn't be the default environment's: with the default ready,
  // another one's build is what the check waits for.
  const building = environments?.some((item) => item.rootfs === "building");
  if (rootfs === "ready" && !building)
    return { ...(await readiness()), preparing: false };
  return {
    ...read,
    preparing: rootfs === "building" || (rootfs === "ready" && !!building),
  };
}

/** On microVMs, with every other check that was asked passed. */
const onlyTheImage = ({ ready, checks, sandbox }: Read) =>
  !ready &&
  sandbox.backend === "firecracker" &&
  checks.image_present === false &&
  checks.image_present_asked !== false &&
  Object.entries(checks).every(
    ([key, passed]) =>
      passed ||
      key === "image_present" ||
      key.endsWith("_asked") ||
      checks[`${key}_asked`] === false,
  );
