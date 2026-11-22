# Building a connector

> To be written.

A connector is a tool server that speaks MCP over HTTPS outside the task's sandbox. The gateway calls it on the
agent's behalf and sends the credential itself, so the agent never holds it; an administrator adds it on the
Connectors settings page with its address, how the credential is sent, and which tools the agent may use
([Extensions](../admin-guide/extensions.md#connectors), [Connectors](../admin-guide/settings-environments.md#connectors)).
This page will describe how to build and test one for this product. Until then, the
[extension catalogue](../catalog/README.md) describes the conformance check that tested servers have passed.
