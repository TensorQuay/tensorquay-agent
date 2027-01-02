import { api } from "../api/client";
import type { Endpoint } from "../api/operations";

import { linesOperations } from "./lines-operations";

const ask = (
  name: keyof typeof linesOperations,
  id: string,
  body: object,
): Promise<void> => {
  const endpoint: Endpoint = { name, ...linesOperations[name] };
  return api.request(endpoint, () => undefined, {
    parameters: { id },
    body: JSON.stringify(body),
  });
};

/** Lets a watcher's waiting lines go to the agent now. The same press again does nothing. */
export const sendLines = (id: string) => ask("sendWatcherLines", id, {});

/** Throws them away, up to the one named, the newest its person has seen. */
export const discardLines = (id: string, through: string) =>
  ask("dropWatcherLines", id, { through });
