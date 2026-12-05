# Settings pages
<!-- Tests: WEB-U-131, WEB-U-134. -->

Open **Settings** from the Account menu. The sections are listed on the left in three groups (on a narrow screen,
**Section** above the page opens the same groups as a menu):

- **Your account**, for every person: **Account**, **API tokens**, **Keys** and **Agent profiles**;
- **Administration**, for administrators: **Overview**, **People**, **Models**, **Environments**, **Connectors**,
  **Decision engines**, **Internet access** and **Limits**; the installation's shared keys are on **Keys**, under **Shared**;
- **Operations**, for administrators: **Usage**, **Sandboxes** and **Status**.

This chapter covers them all. Labels in **bold** are the words on the page. The pages' old addresses still work and
lead to the new ones.

Adding or editing something with several parts (a model route, an environment, an agent profile) opens a page of its
own, in one column: each field's label above it, and a list of choices (tools, connectors, capabilities, built-in
images) as a grid across the whole width. A choice among a few options (a model, a protocol, a unit) opens its list
below it; the chosen option shows in the field. **Save** and **Cancel** stay at the bottom, and leaving with unsaved
changes asks first. A refused save moves to the first field to fix, and the line by **Save** counts the fields left.

Each page loads its list when it opens. If loading fails, the page says so, for example "The model routes could not be
loaded.", and offers to try again. A refused save shows the reason next to the field it concerns, in the language the
person has chosen.

Each group of sections has a page of its own:

| Page | What it covers |
|---|---|
| [Your account](settings-account.md) | **Account**, **API tokens**, **Keys** (for web services, Git hosts and connectors) and **Agent profiles**: every person's own settings |
| [People](settings-people.md) | Invite someone, manage people's roles and accounts, reset a password |
| [Models and decision engines](settings-models.md) | Model routes: the list, checking a route, local models, adding and editing; decision engines |
| [Shared keys](settings-shared-keys.md) | The installation's shared keys, who may use each, rotation reminders and reads; shared keys for web services |
| [Internet access](settings-internet-access.md) | The allow-list, internal servers, ready-made lists, Recently refused and web search |
| [Limits](settings-limits.md) | The overridable limits, helpers and waking agents in channels |
| [Environments and connectors](settings-environments.md) | Built-in environments, building one from a recipe, your own images; connectors |
| [Operations](settings-operations.md) | **Status**, **Sandboxes** and **Usage** |

## Overview
<!-- Tests: WEB-U-077, WEB-U-318. -->
**Overview** is where an administrator lands in **Settings**; a member lands on **Account** instead. It says whether
tasks can start, what is set up, and what still needs doing, one line each, with a link to the page that changes it:

- Whether tasks can start: "All … checks pass. Tasks can start.", or how many checks fail and which, with
  **View status** ([Status](settings-operations.md#status)).
- **Models**: how many routes there are and how their checks stand, with **Check them** while any is not verified, or
  **Manage** ([Models](settings-models.md#models)).
- **People**: how many people have accounts and how many invitations are waiting, with **Manage** ([People](settings-people.md#people)).
- **Desktop** and **Teams**, only when the installation has them: tasks can use a desktop, and a task leads helpers
  when you ask it to.

Under **Needs attention** it lists what is missing, each with its action: "No internet access is allowed yet. Tasks
can't install packages." with **Allow sites**, and shared keys due for rotation with **Review keys**. Each line loads on
its own: one that can't load says so, for example "The people could not be loaded.", and the others still show.

## Where each section went

This chapter was one page until 22 Nov 2026. A link to one of its old sections lands here; each row leads on.

| Section | Now on |
|---|---|
| <a id="people"></a>People | [People](settings-people.md#people) |
| <a id="sandboxes"></a>Sandboxes | [Sandboxes](settings-operations.md#sandboxes) |
| <a id="status"></a>Status | [Status](settings-operations.md#status) |
| <a id="models"></a>Models | [Models](settings-models.md#models) |
| <a id="shared-keys"></a>Shared keys | [Shared keys](settings-shared-keys.md#shared-keys) |
| <a id="shared-keys-for-web-services"></a>Shared keys for web services | [Shared keys for web services](settings-shared-keys.md#shared-keys-for-web-services) |
| <a id="internet-access"></a>Internet access | [Internet access](settings-internet-access.md#internet-access) |
| <a id="limits"></a>Limits | [Limits](settings-limits.md#limits) |
| <a id="connectors"></a>Connectors | [Connectors](settings-environments.md#connectors) |
| <a id="decision-engines"></a>Decision engines | [Decision engines](settings-models.md#decision-engines) |
| <a id="environments"></a>Environments | [Environments](settings-environments.md#environments) |
| <a id="usage"></a>Usage | [Usage](settings-operations.md#usage) |
| <a id="account"></a>Account | [Account](settings-account.md#account) |
| <a id="api-tokens"></a>API tokens | [API tokens](settings-account.md#api-tokens) |
| <a id="keys"></a>Keys | [Keys](settings-account.md#keys) |
| <a id="agent-profiles"></a>Agent profiles | [Agent profiles](settings-account.md#agent-profiles) |
