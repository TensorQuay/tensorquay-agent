# Developers

Everything the web app does, it does through the gateway's HTTP API, and a script or another system can do the same
with a personal API token: start tasks, send them messages, read what the agent did, and manage the installation if
the token's owner is an administrator.

| Page | Content |
|---|---|
| [Your first API call](first-api-call.md) | Create a token, start a task, send it a message and read its events |
| [Call the agent from another system](call-from-another-system.md) | Start a task from a profile, upload its input, wait for the run's end and download the result files |
| API reference | Every operation, its fields and its refusals: on the documentation site, rendered from [openapi.json](../../crates/tqa-gateway/openapi.json) |
| [Protocol reference](../protocol-reference.md) | The frames and events a task's event stream carries |
| [Building a connector](connectors.md) | A remote MCP server the gateway calls with a credential: what it must do, credentials, registration, limits; no OAuth |
| [Building a decision engine](decision-engines.md) | The `decision/v1` protocol: the two consultation points, exposure, the decisions, fallback, budgets, the reference engine and ext-check |
| [Building an environment](environments.md) | An image FROM Workstation or Minimal, what the gateway checks, registration by ID, the microVM root filesystem |
| [Writing skills](skills.md) | Instructions and helper files the agent reads on demand: the format, the limits, where skills live, an example |
