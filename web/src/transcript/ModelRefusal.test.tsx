import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { ApiError } from "../api/error";

import { requestFailureMessage } from "./action-failure";
import { OptimisticMessage } from "./OptimisticMessage";

const WHY =
  "Not sent. This model's settings aren't valid, so no task can start with it.";

function refused(role: "admin" | "member", field: string) {
  const client = new QueryClient();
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
  return screen.getByRole("alert");
}

// WEB-U-759 (GW-I-600): a message to a model that no task can start with says so, and what this person can do about it.
describe("WEB-U-759 a model no task can start with", () => {
  it("tells a member to choose another model or to ask", () => {
    const alert = refused("member", "local.reasoning");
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
    (field, model, next) => {
      const alert = refused("admin", field);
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
