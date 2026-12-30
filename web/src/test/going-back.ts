import type { Conversation, User } from "../protocol/generated/api";

import { conversationId } from "./frames";
import { LIMITS } from "./user";

/** The person and the task of the tests that go back to an earlier point. */
export const me = "0195d8c0-0000-7000-8000-0000000000aa";
export const person: User = {
  id: me,
  email: "ana@example.invalid",
  role: "member",
  features: { agent_teams: false },
  internet: "none",
  limits: LIMITS,
};

export const task: Conversation = {
  id: conversationId,
  owner_id: me,
  title: "Plan the autumn fair",
  model_route: "local",
  template: "minimal",
  pinned: false,
  title_source: "message",
  backend: "docker",
  state: "active",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  last_activity_at: "2026-01-01T00:00:00Z",
  workspace_id: "0195d8c0-0000-7000-8000-0000000000ff",
  mcp_servers: [],
  connectors: [],
  team: null,
  left_out: [],
};
