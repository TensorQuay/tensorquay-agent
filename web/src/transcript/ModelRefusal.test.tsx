import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { ApiError } from "../api/error";

import { requestFailureMessage } from "./action-failure";
import { OptimisticMessage } from "./OptimisticMessage";

const WHY =
  "Not sent. This model's settings aren't valid, so no task can start with it.";

async function refused(
  role: "admin" | "member",
  field: string,
  items: { name: string; model: string; display_name: string | null }[] = [],
) {
  const client = new QueryClient();
  client.setQueryData(["models"], { items });
  client.setQueryData(["session"], { id: "1", role });
  const error = new ApiError(
    409,
    "model_settings_invalid",
    "Private diagnostic",
    undefined,
    [{ field, reason: "reasoning_invalid" }],
  );
  render(
    <QueryClientProvider client={client}>
      <OptimisticMessage
        text="Hello"
        failed
        message={requestFailureMessage(error)}
        error={error}
      />
    </QueryClientProvider>,
  );
  // Its code comes with a message's failure (WEB-U-877).
  await waitFor(() => {
    expect(screen.getByRole("alert")).not.toBeEmptyDOMElement();
  });
  return screen.getByRole("alert");
}

// WEB-U-759 (GW-I-600): a message to a model that no task can start with says so, and what this person can do about it.
describe("WEB-U-759 a model no task can start with", () => {
  it("tells a member to choose another model or to ask", async () => {
    const alert = await refused("member", "local.reasoning");
    expect(alert).toHaveTextContent(
      `${WHY} Choose another model, or ask an administrator to check it.`,
    );
    expect(screen.queryByRole("link")).toBeNull();
  });

  it.each([
    ["local.reasoning", "local", "Check its allowed reasoning levels."],
    ["qwen.v2.model", "qwen.v2", "Check its model name."],
    ["a b.name", "a b", "Check its settings."],
  ])(
    "tells an administrator which setting, with the way there (%s)",
    async (field, model, next) => {
      const alert = await refused("admin", field);
      expect(alert).toHaveTextContent(`${WHY} ${next} Open ${model}`);
      expect(alert).not.toHaveTextContent("ask an administrator");
      expect(
        screen.getByRole("link", { name: `Open ${model}` }),
      ).toHaveAttribute(
        "href",
        `/settings/models/${encodeURIComponent(model)}`,
      );
    },
  );
});

// F176: the link read "Open local", the route's internal name, where the pickers say what people call the model.
describe("WEB-U-803 the link to the model at fault", () => {
  it.each([
    ["My Qwen", "Open My Qwen"],
    [null, "Open Qwen3 8b"],
  ])("says its name as the pickers do (%s)", async (display_name, name) => {
    await refused("admin", "local.reasoning", [
      { name: "local", model: "qwen3-8b", display_name },
      { name: "other", model: "other", display_name: "Other" },
    ]);
    expect(screen.getByRole("link", { name })).toHaveAttribute(
      "href",
      "/settings/models/local",
    );
  });
});
