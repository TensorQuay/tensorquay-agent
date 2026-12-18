# The agent knows which model it runs on

**State:** decided by the Product Owner on 15 Dec 2026, for 18.5.1. **Builds on:** ADR-0007 (model routes and the text
protocol), CORE-U-041 to CORE-U-043 (a run falls back to the next route). **Tests:** CORE-U-098, PROMPT-U-032.

## The problem

Asked which model or version it was, a task on a route whose model came from one vendor answered with another vendor's
name and model. Nothing the agent reads names its model: the base system prompt doesn't, and the system text is
built once per run while the route is chosen per call, a fallback route included. So the model guesses, and a model
trained on others' transcripts can guess wrong. The guess is the model's; that no instruction names the model is ours.

## Decision

Each model call's system slot ends with one line that names the model and the route the call goes to:

> You run on the model `<model>` (route `<route>`); if asked which model you are, say so.

The fewest words that still tell the agent what to answer, about 20 tokens on every call.

- **Where:** tqa-core builds each call's system slot (`request.rs`, `system`) from the run's prompt and the call's
  route, so the call that goes out names its own model, a fallback call the fallback's. The words live in tqa-prompt
  (`model_identity`), versioned like the other model-facing text.
- **What:** only the route's `model` and `name`, as the administrator wrote them. Never its address, its key reference
  or any other setting.
- **The cache:** the line is the same for every call on one route and comes last in the system slot, so a run on one
  route keeps its cached prefix. A fallback call uses another route, and so another cache, already.

## Not chosen

- **The line in the base prompt.** It is built once per run, before the route of each call is known, so a fallback
  call would name the wrong model.
- **Telling the model its vendor.** The route knows its protocol, not who trained the model behind it; the line says
  only what the route knows.
