import { copied, LINES, lines, open, report } from "./pdf-text";
import { expect, test } from "./test";

// WEB-E2E-372: a PDF's text is selected as in any reader, also when the mouse goes past the end of a line or below the
// text, as everybody's does: exactly the lines gone over are copied. Before, the last line gave an empty line, and the
// first brought the second along.

for (const [name, past] of [
  ["just past the end of the line", { x: 1, y: 0 }],
  ["far to the right of it", { x: 80, y: 0 }],
] as const)
  test(`WEB-E2E-372 a line of a PDF is copied when the mouse ends ${name}`, async ({
    page,
  }) => {
    await page.route(/files\/download\?.*brief\.pdf/, (route) =>
      route.fulfill({ contentType: "application/pdf", body: report() }),
    );
    await open(page, /^brief\.pdf/);
    for (const line of LINES)
      expect(lines(await copied(page, line, line, past))).toEqual([line]);
    expect(lines(await copied(page, LINES[0], LINES[1], past))).toEqual(
      LINES.slice(0, 2),
    );
    expect(lines(await copied(page, LINES[0], LINES[2], past))).toEqual(LINES);
  });

test("WEB-E2E-372 below the last line the text gone over stays selected", async ({
  page,
}) => {
  await page.route(/files\/download\?.*brief\.pdf/, (route) =>
    route.fulfill({ contentType: "application/pdf", body: report() }),
  );
  await open(page, /^brief\.pdf/);
  expect(
    lines(await copied(page, LINES[1], LINES[2], { x: 10, y: 60 })),
  ).toEqual(LINES.slice(1));
});
