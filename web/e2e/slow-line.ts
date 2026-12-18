import { once } from "node:events";
import { connect, createServer, type AddressInfo, type Socket } from "node:net";

/**
 * A line to the fake front whose speed is set while it runs, and which can be cut. The browser's own emulation of a slow
 * network can't cut a stream that is open: switched to offline, it hands the page all that the server has sent.
 */
export async function slowLine() {
  const sockets = new Set<Socket>();
  let speed = Number.POSITIVE_INFINITY;
  let free = 0;
  let tearing = false;
  const pause = (ms: number) => new Promise((done) => setTimeout(done, ms));
  async function down(from: Socket, to: Socket) {
    for await (const chunk of from as AsyncIterable<Buffer>)
      for (let at = 0; at < chunk.length; at += 2048) {
        const part = chunk.subarray(at, at + 2048);
        // Half an event reaches the browser, then the line is gone.
        const event = tearing ? part.indexOf("data: {") : -1;
        if (event >= 0) {
          tearing = false;
          to.write(part.subarray(0, event + 24));
          await pause(100);
          cut();
          return;
        }
        // All connections share the line.
        const now = Date.now();
        free = Math.max(now, free) + (part.length * 1000) / speed;
        if (free > now) await pause(free - now);
        if (to.destroyed) return;
        if (!to.write(part))
          await Promise.race([once(to, "drain"), once(to, "close")]);
      }
    to.end();
  }
  const cut = () => {
    for (const socket of sockets) socket.destroy();
  };
  const server = createServer((near) => {
    const far = connect(3100, "localhost");
    for (const [socket, other] of [
      [near, far],
      [far, near],
    ] as const) {
      sockets.add(socket);
      socket.on("error", () => undefined);
      socket.on("close", () => {
        sockets.delete(socket);
        other.destroy();
      });
    }
    near.pipe(far);
    down(far, near).catch(() => near.destroy());
  });
  server.listen(0, "localhost");
  await once(server, "listening");
  return {
    origin: `http://localhost:${String((server.address() as AddressInfo).port)}`,
    /** Bytes a second from the server to the browser, over all its connections. */
    limit: (bytes: number) => {
      speed = bytes;
    },
    /** Ends every open connection; the next ones go through. */
    cut,
    /** Ends every open connection in the middle of the next event of a stream. */
    tear: () => {
      tearing = true;
    },
    close: () => {
      server.close();
      cut();
    },
  };
}
