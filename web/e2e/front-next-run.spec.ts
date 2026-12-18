import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// The fake front's own rule (WEB-E2E-179): a run's last frame comes a moment after its end, and a message sent in that
// moment starts a run of its own. The old run's end once stopped the new run's clock, and the message stood on "Sending…".
test("WEB-E2E-179 a message sent the moment a run ends gets its run", async ({
  page,
}) => {
  await signIn(page);
  const path = await createConversation(page);
  const task = `/api/v1/conversations/${path.split("/").at(-1)}`;
  await page.goto(path);
  const { runs: ended, numbers } = await page.evaluate(async (url) => {
    const send = (text: string) =>
      fetch(`${url}/messages`, {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "idempotency-key": crypto.randomUUID(),
        },
        body: JSON.stringify({ text }),
      });
    return new Promise<{ runs: number; numbers: number[] }>((resolve) => {
      let runs = 0;
      const numbers: number[] = [];
      const stream = new EventSource(`${url}/events?stream=1`);
      const stop = setTimeout(() => {
        stream.close();
        resolve({ runs, numbers });
      }, 10_000);
      stream.onmessage = ({ data }: MessageEvent<string>) => {
        const frame = JSON.parse(data) as {
          seq?: number;
          event?: { type: string };
        };
        if (frame.event) numbers.push(frame.seq ?? 0);
        if (frame.event?.type !== "run.completed") return;
        runs += 1;
        if (runs < 3) return void send(`Summarize it, part ${runs + 1}.`);
        clearTimeout(stop);
        stream.close();
        resolve({ runs, numbers });
      };
      stream.onopen = () => void send("Summarize it, part 1.");
    });
  }, task);
  expect(ended, "runs that ended").toBe(3);
  expect(numbers, "each frame's own number, in order").toEqual(
    numbers.map((_, index) => index + 1),
  );
});
