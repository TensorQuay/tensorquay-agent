# Settings: your account

## Account
<!-- Tests: WEB-U-078. -->
Every person has this page. It shows the person's **Email** and **Role**, and sets the **Theme** and **Language**,
as the Account menu also does.

## API tokens
<!-- Tests: WEB-U-023, WEB-E2E-020. -->
Every person has this page. Programs and scripts use an API token instead of the person's password, sent as
`Authorization: Bearer <token>`. A token acts as the person who created it, with their role.

**Create token** asks for a **Name** and when it **Expires in**: 7, 30, 90 (the default), 180 or 365 days. The token
is shown once, when it is created: copy it then. The list shows each token's name, a short hint of the token, when
it was **Created**, when it **Expires** and when it was **Last used**. An expired token stays listed, greyed and marked
**Expired**, until it is revoked. **Revoke token** asks first; revoking stops programs using the token at once. A
person can hold up to 50 tokens.

An API token cannot change shared secrets or Git credentials; those need a signed-in browser session. An
administrator's token can change model routes, egress rules and limits through the API.

The API is described in `crates/tqa-gateway/openapi.json` in the repository (OpenAPI 3): every route, its fields and
its refusals, with the same error codes the pages explain.

## Keys
<!-- Tests: WEB-U-076, WEB-U-044, WEB-U-053, WEB-U-141, WEB-U-149. -->
Every person has this page: the keys the agent uses for them. First their **Keys for web services**, then
**Keys for connectors**, in one table by the connector each is for, with "For a connector" under its name; each
section says under its heading what it is for. People never see git words here. **Add a key for a connector** asks "Which service is it for?" first: each connector that takes a person's
key, the ones still **Needed** first. Everyone switches between their own keys, **Mine**, and the **Shared** keys:
an administrator manages those (see [Shared keys](settings-shared-keys.md#shared-keys)), a member reads the ones they may use.

Keys are write-only: after saving, a key is never shown again. Each person's keys are their own: nobody else,
administrators included, can see or use them. Saving needs a signed-in browser session; an API token cannot change
them. **Reads**, in a row's … menu, lists each time a task of yours used that key, as the Shared keys page's
[Reads](settings-shared-keys.md#reads) do.

### Keys for web services
<!-- Tests: WEB-U-141, WEB-U-142, WEB-U-143. -->
**Keys for web services**, above the rest, are the keys a person's tasks send to a service's web address, such as an
API token for GitHub: **Add a key for a web service**, each key's page, and what a task shows when it uses one are in
the [user guide](../user-guide/keys.md). An administrator sees that members' keys exist, never their names or values
(see [Members' own keys](settings-shared-keys.md#members-own-keys)).

### Keys for Git hosts
<!-- Tests: WEB-U-149, WEB-U-142. -->
A key for a Git host is a key for a web service (ADR-0037 §7): add one for the host's address, such as
`github.com/acme`, and Git over https in a task uses it by itself. The keys people used to save for a project link were
copied into keys for their web addresses, each marked **Check the name**; Keys lists no project keys any more, and
**Add a key for a connector** offers none.

The agent's own tool for saving changes is retired; older tasks still show its lines. Where one failed for lack of a
key, it reads "Couldn't save the changes to example.com/team/report" and links to "Add the key for example.com" (or
"Add a key in Settings › Keys" when it named no site), which opens **Keys**. The work stays as it was in the workspace; after adding a key for that web address, ask the agent to save
the changes again.

### Keys for connectors
<!-- Tests: WEB-U-044. -->
Each connector that takes a person's key is listed with its state: **Added**, **Needed** (the connector requires one
and none is held) or **Optional**. A connector that sends no key isn't listed.

- **Add** or **Replace** opens one masked field, **Key** or **Header value**. The value is sent once to the gateway and
  never shown again; it applies from the agent's next connection to that service.
- **Remove**, in the row's … menu, takes the person's key away; the shared key applies again, if the administrator
  set one.
- A key counts only for the connector's current address: if an administrator moves the connector, add it again.

## Agent profiles
<!-- Tests: WEB-U-049, WEB-U-059, WEB-U-104, WEB-U-105, WEB-E2E-033, E2E-PROFILE-018. -->
Every person has this page (its old address, `/settings/profiles`, leads here). An agent profile sets a task up for
one kind of work, such as a Researcher with web access or a Reviewer who only reads: its instructions, and the model,
environment and tools it uses. Models and environments are what an administrator sets up; a profile chooses among
them. People choose one in the New task picker when they start a task; what the profile sets is then fixed for that
task, and the task's bar says so. With no profiles at all, the page shows one empty state with **Add agent profile**.

### The list
**Your agent profiles** are only yours. **Shared agent profiles** are for everyone, and only administrators add, edit
or delete them; anyone can **Duplicate** a shared profile to make their own copy. A profile you can change has
**Edit** and a … menu with **Duplicate** (for a shared one) and **Delete**; a shared one you can only read has
**Duplicate** alone. **Add agent profile**, **Edit** and **Duplicate** each open the profile's own page. **Status** reads **Ready**, or
**Can't be used** with the reason, such as "Its model route no longer exists." or "A tool server it lists no longer
exists." Fix what the reason names, or edit the profile.

### Add or edit an agent profile
Choose **Add agent profile**, or **Edit** on a profile: it opens on a page of its own, with **Agent profiles** at the
top to go back and **Save** and **Cancel** at the bottom; leaving with unsaved changes asks first. "An agent profile can only take away from what this
installation allows. It can lower a limit and choose fewer tools, skills or connectors, never more." There is no
approval policy and there are no rules: the task's tools decide what the agent can do, and the network allow-list
(**Internet access**) decides what it can reach. **Save** saves it. A shared profile you can't change opens read-only,
with **Close**.

| Part | Fields |
|---|---|
| **Basics** | **Display name**, the ID made from it ("ID: code-review"; **Change** to type your own; fixed once created), **Description** |
| **Instructions** | **Instructions for the agent**, up to 16 KiB |
| **Model and environment** | **Model** and **Environment**: one of each, or **The task chooses** |
| **Tools** | Every built-in tool, ticked unless the profile leaves it out, with **All** to tick or clear them at once (see below) |
| **Skills** | **Skills offered**: **All skills**, **No skills** or **Only these skills**, with the **Skill names** |
| **Connectors** | The connectors the agent may use; on a shared profile, also its **Tool servers** |
| **Limits** | **Steps per run**, **Seconds per run**, **Output tokens per reply**, **Bytes per tool result**, and **When the workspace is busy** |
| **Sharing** | For administrators: **Shared with everyone** on a new profile |

The tools are shown as cards, one per group, with **All** above them; each tool has a line on what it lets the agent
do: **Files** (**Read files**, **Write
files**, **Edit files**), **Finding** (**Find files**, **Search file contents**), **Commands** (**Run commands**: run
commands in the task's computer), **Notes**, **Web** (**Fetch web pages**), **Skills** (**Use skills**) and
**Channels**. A profile with every tool ticked allows every tool, including ones a later version adds; untick a tool
to leave it out (at least one stays). A profile of read-only tools (**Read files**, **Find files**, **Search file
contents**) makes tasks that can look but not change anything.

Among the tools are the four channel tools: **Post to channels**, **Read channels**, **Wait on channels** and
**Claim channel tasks**. A task has them only while it belongs to a channel, so leaving them ticked costs nothing
elsewhere. An empty limit uses the installation's.
**When the workspace is busy** decides whether a new run **Wait for it** or **Don't start** while another task uses
the workspace.

**Tool servers** are the tool servers (MCP) that run beside a task in its environment (see
[Extensions](extensions.md)). On this page only a shared profile chooses them, so an administrator sets them. Each
one is listed with where it runs, for example on by default, or only in some environments. Turning
**Shared with everyone** off removes them. A profile can list at most 8 connectors and tool servers together.

A profile's rules, which ask or deny before a tool runs, are set through the API; the form shows how many there are.

### Delete an agent profile
**Delete** asks for confirmation (**Delete agent profile**). "Tasks already made from this agent profile keep what it
set; only new tasks lose it."
