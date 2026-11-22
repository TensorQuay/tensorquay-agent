# Building a decision engine

> To be written.

A decision engine is a service a task consults at each step, to choose the model, narrow the tools or stop the step.
Your own engine speaks this product's `decision/v1` protocol, and the gateway relays each question to it with the
engine's key, which the agent never holds ([Decision engines](../admin-guide/decision-engines.md)). The endpoints and
the relay are in the [decision engine API](../admin-guide/decision-engines-api.md). This page will describe how to
write and test an engine of your own.
