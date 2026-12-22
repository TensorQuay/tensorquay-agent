import { once } from "node:events";
import { createServer, request } from "node:http";
import type { AddressInfo } from "node:net";

/**
 * A gateway that takes a while: between the browser and the fake front, it works for a second on the requests that match.
 * As the gateway does, it drops a request whose sender has gone before it is done.
 */
export async function busyServer() {
  const heard: string[] = [];
  let slow: RegExp | null = null;
  let refusal = 0;
  const server = createServer((from, to) => {
    let gone = false;
    to.on("close", () => {
      gone = !to.writableEnded;
    });
    from.on("error", () => undefined);
    const parts: Buffer[] = [];
    from.on("data", (part: Buffer) => parts.push(part));
    from.on("end", () => {
      const work = async () => {
        const path = (from.url ?? "").split("?")[0] ?? "";
        const name = `${from.method ?? ""} ${path.split("/").pop() ?? ""}`;
        if (slow?.test(name)) {
          await new Promise((done) => setTimeout(done, 1000));
          if (gone) return heard.push(`${name} dropped`);
          heard.push(name);
          if (refusal) {
            to.writeHead(refusal, { "content-type": "text/plain" });
            return to.end("no");
          }
          // A slow Stop and send now is answered here, never passed on: the fake front's would stop the run, and the
          // test leaves the page while it is on its way.
          if (name.endsWith("send-now")) {
            to.writeHead(202, { "content-type": "application/json" });
            return to.end(
              JSON.stringify({
                accepted: true,
                conversation_id: path.split("/")[4],
              }),
            );
          }
        }
        const onward = request(
          {
            port: 3100,
            host: "localhost",
            method: from.method,
            path: from.url,
            headers: from.headers,
          },
          (answer) => {
            to.writeHead(answer.statusCode ?? 502, answer.headers);
            answer.pipe(to);
            to.on("close", () => answer.destroy());
          },
        );
        onward.on("error", () => to.destroy());
        return onward.end(Buffer.concat(parts));
      };
      void work();
    });
  });
  server.listen(0, "localhost");
  await once(server, "listening");
  return {
    origin: `http://localhost:${String((server.address() as AddressInfo).port)}`,
    /** What it worked on, by method and last part of the path; "dropped" if the sender had gone before it was done. */
    heard,
    /** Takes a second for the requests that match, and refuses them then if a status is given. */
    busy(match: RegExp | null, status = 0) {
      slow = match;
      refusal = status;
    },
    close() {
      server.closeAllConnections();
      server.close();
    },
  };
}
