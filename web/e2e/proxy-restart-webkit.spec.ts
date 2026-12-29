import { createServer, request, type Server } from "node:http";
import { type AddressInfo } from "node:net";

import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-183 in Safari's engine, with a real proxy between the browser and the server, as Playwright neither answers nor
// reports WebKit's event streams itself: the server restarts, the proxy says 502 for it meanwhile, which ends the stream
// for good, and the open task comes back by itself with what was typed.
test.use({ browserName: "webkit" });

let proxy: Server;
let away = false;
let streams = 0;
test.beforeAll(async () => {
  proxy = createServer((asked, answer) => {
    const url = new URL(asked.url ?? "", "http://localhost:3100");
    const stream = url.searchParams.get("stream") === "1";
    if (stream) streams += 1;
    if (away && url.pathname.startsWith("/api/")) {
      answer.writeHead(502, { "content-type": "text/plain" });
      answer.end("Bad Gateway");
      return;
    }
    const passed = request(
      url,
      { method: asked.method, headers: asked.headers },
      (given) => {
        answer.writeHead(given.statusCode ?? 502, given.headers);
        given.pipe(answer);
        given.on("error", () => answer.destroy());
      },
    );
    passed.on("error", () => answer.destroy());
    answer.on("close", () => passed.destroy());
    asked.pipe(passed);
  });
  await new Promise<void>((ready) => proxy.listen(0, "127.0.0.1", ready));
});
test.afterAll(() => {
  proxy.closeAllConnections();
  proxy.close();
});

test("WEB-E2E-183 in WebKit an open task comes back by itself after a proxy answered for the gateway", async ({
  browser,
  baseURL,
  page: first,
}) => {
  test.setTimeout(120_000);
  const { port } = proxy.address() as AddressInfo;
  // Signed in beside the proxy: the test's own requests would ask it for a tunnel.
  await signIn(first);
  const path = await createConversation(first);
  const context = await browser.newContext({
    baseURL: baseURL ?? "",
    storageState: await first.context().storageState(),
    proxy: { server: `http://127.0.0.1:${port}`, bypass: "<-loopback>" },
  });
  const page = await context.newPage();
  await page.goto(path);
  const box = page.getByRole("textbox", { name: "Message", exact: true });
  await expect(box).toBeEnabled();
  await box.fill("Review the workspace");
  await box.press("Enter");
  await expect(page.getByLabel("Run status")).toHaveText(/^Done/);
  await box.fill("Not sent yet");
  expect(streams, "the stream goes through the proxy").toBeGreaterThan(0);

  away = true;
  const asked = streams;
  const id = path.split("/").pop() ?? "";
  const restarted = await first.request.post(
    `/__fake/restart?conversation=${encodeURIComponent(id)}`,
  );
  expect(restarted.status()).toBe(204);
  await expect(page.getByText("Reconnecting to the task…")).toBeVisible();
  await page.waitForTimeout(12_000);
  expect(streams, "asked for again, and answered 502").toBeGreaterThan(asked);
  await expect(page.getByText("Reconnecting to the task…")).toBeVisible();
  await expect(page.getByText("The live connection is closed.")).toHaveCount(0);
  await expect(box).toHaveValue("Not sent yet");

  away = false;
  await expect(page.getByText("Reconnecting to the task…")).toHaveCount(0, {
    timeout: 45_000,
  });
  await expect(box).toHaveValue("Not sent yet");
  await box.press("Enter");
  await expect(
    page.getByRole("article", { name: "Your message" }).last(),
  ).toContainText("Not sent yet");
  await expect(box).toHaveValue("");
  // The answer comes over the new stream.
  await expect(page.getByRole("button", { name: /^Worked for / })).toHaveCount(
    2,
    { timeout: 20_000 },
  );
  await context.close();
});
