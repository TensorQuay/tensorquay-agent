# ADR-0047: How much the agent thinks, chosen per task

- Status: Accepted (21 Dec 2026)
- Deciders: product, gateway, web
- Related: ADR-0011 (task settings for the next run), ADR-0031 (connectors), the route settings in the admin guide

## Context

A model route can accept a reasoning level: the administrator turns on **This route accepts a reasoning level** and sets
the **Allowed levels** and the **Default level** (and, for protocols that take a budget instead of an effort, a token
budget per level). Every request on that route then sends the default level. A person can't change it: a task that
needs a careful answer and a task that needs a quick one get the same level, and the only way round is two routes to
the same model, which a person has to know about and pick.

Chat apps let people choose how much the model thinks, and show only the choices the chosen model supports. People
expect the same here.

What already exists:

- The route's allowed levels and default are stored, and `GET /models` already lists them per model.
- The gateway hands the runtime a route snapshot with `reasoning.allowed`, `reasoning.default` and
  `reasoning.budget_tokens`, in `session.config` and again in `session.update` when a task's route changes between runs.
- The runtime sends the snapshot's `reasoning.default` with every request, the way each protocol takes it:
  `reasoning.effort` on Responses, the route's named field on Chat Completions, a thinking budget on Messages.

## Decision

1. **A task has a reasoning level.** It's stored with the task (`reasoning_level`, empty meaning the route's default).
   A person chooses it when starting a task and changes it between runs, as they change the model. It can't change
   during a run.
2. **The choices are the route's allowed levels, in the administrator's order.** The default is marked. A route that
   accepts no level offers no choice. A level the route doesn't allow is refused: `400 invalid_request`, naming
   `reasoning_level` with the reason `level_not_allowed`.
3. **The gateway sends the task's level in the place of the route's default.** The route snapshot in `session.config`
   and `session.update` carries the task's level as `reasoning.default` when the route allows it. Each fallback route
   gets the same level when it allows it, and its own default otherwise. The runtime and the protocol don't change,
   and a runtime from an earlier release applies the level too. The gateway's own short call that names a new task
   (its title, recorded as `title` usage) keeps the route's default: it isn't the agent's work, and a higher level
   would only cost more for a few words and risk running out of its small output allowance.
4. **Changing the model keeps the level when the new route allows it.** Otherwise the task goes back to the new route's
   default, and the answer says so (`reasoning_level` is empty), so the page can tell the person.
5. **The administrator's settings stay the limit.** If a route stops allowing a task's level, the gateway clears the
   task's level, so the task uses the route's default from its next run and the API reports what is in force;
   allowing the level again later doesn't bring it back. An administrator's change to a route reaches open tasks as
   route changes already do. A route changed outside the Models page (in the configuration file) is checked when the
   runtime gets it: a level it no longer allows isn't sent.
6. **An agent profile may set the level.** A task made from such a profile gets it and can't choose another
   (`422 set_by_profile`), as with the route, and the conversation lists `reasoning_level` among the fields its
   profile sets. The profile's level must be one its route allows.
7. **Out of scope:** a level per message (a run is usually one message, so a change between runs serves the same need);
   levels for an agent team's helpers, which use their own route's default as today.

## Consequences

- One new column on conversations, one new field on the conversation, its creation and its change, and one on agent
  profiles; one new refusal reason (`level_not_allowed`). No new endpoint, no new error code and no protocol revision.
- The web shows a **Thinking** choice beside **Model** and **Environment**: on a new task, in the task header, and on a
  narrow screen as an icon with the level in its tooltip.
- Usage pages already show reasoning tokens, so people can see what a higher level costs.
- An existing task keeps the route's default until someone chooses a level, so upgrading changes nothing.
