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
| [Building a connector](connectors.md) | A tool server outside the sandbox that the gateway calls with a credential (to be written) |
| [Building a decision engine](decision-engines.md) | A service a task consults at each step (to be written) |
| [Building an environment](environments.md) | An environment (sandbox template) with your own tools (to be written) |
| [Writing skills](skills.md) | Instructions and helper files the agent reads on demand: the format, the limits, where skills live, an example |
