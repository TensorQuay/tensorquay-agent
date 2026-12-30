# Design notes

Short notes on open product questions: each sets out the options, recommends one and names the tests it would need.
They are proposals for the Product Owner and the technical lead to decide, not the contract. An accepted note becomes an
ADR amendment (or a new ADR) and TEST-PLAN rows before any code (DEV-GUIDELINES §1); a declined one is closed here with
the reason.

| Note | Question | State |
|---|---|---|
| [Linux machines as task environments](bare-host-dev-plan.md) | How can a machine host several workspaces with different limits? | Proposed in [ADR-0049](../adr/ADR-0049-bare-host.md) |
| [The agent knows which model it runs on](model-identity.md) | What should the agent say when asked which model it is, and how does it know? | Decided by the Product Owner, 15 Dec 2026: each call's system slot names its route's model, for 18.5.1 |
| [Take over and the agent's last page](take-over-last-page.md) | Should Take over bring back the page the agent stopped on, signed out? | Closed, 10 Dec 2026: since 18.4.0 a run's end keeps the browser, so Take over finds the agent's page (ADR-0039 §6) |
| [Turns on the lead's files](my-files-turns.md) | When one `my_files` helper holds the lead's files for a long run, should it yield, or should the lead be told? | Proposed, 18 Oct 2026 |
| [Refs from an earlier run](stale-refs-across-runs.md) | How should a run stop the model reusing element refs from an earlier run's snapshots? | Proposed, 18 Oct 2026 |
| [The administrator's Sandboxes page and the leak verdict](sandboxes-page.md) | How does an administrator see every running environment across people, stop one, and know nothing unowned survived a sweep? | Accepted by the technical lead with changes, 17 Nov 2026; built on `feat/sandboxes-page` |
| [Moving a workspace between Docker and microVMs](workspace-move.md) | How does a workspace made in Docker move to microVMs, and back? | Not planned: the product owner decided on 4 Dec 2026 that a workspace keeps the backend it was made with; kept for the record |
| [Company-wide rules for small companies](company-rules.md) | What every agent of a company reads, and ready-made role packs | Direction decided by the product owner, 1 Dec 2026 (the small version); how, proposed here |
| [Messages waiting for the agent](waiting-messages.md) | How do messages typed while the agent works show, and how are they removed, edited or sent at once? | Approved by the Product Owner, 18 Dec 2026 (the mock-up); for 18.6.0 |
| [When each message was sent and answered](message-times.md) | What times does a task page show for each message and answer, from which clock? | Proposed, 18 Dec 2026; for 18.6.0 |
| [A task opens at its end](open-at-end.md) | How does a task with a long history open at its end, without its history scrolling by? | Accepted by the technical lead, 15 Dec 2026: the store holds a first load's replay (18.5.1) |
| [A forgotten password](password-reset.md) | How does someone who forgot their password get back in, with no email, and the only administrator too? | Direction decided by the product owner, 14 Dec 2026 (reset links from an administrator or the host); how, proposed here |
| [Your own machine as an environment](bare-host.md) | How does an agent work on a Linux machine itself, local or remote, kept to a workspace, several at once? With its [test cases](bare-host-test-cases.md) | Requested by the Product Owner, 30 Dec 2026; how, proposed here; open for a contributor |
