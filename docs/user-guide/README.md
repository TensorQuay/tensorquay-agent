# TensorQuay Agent: user guide

TensorQuay Agent runs an agent for you in an isolated environment, for research, data, writing, operations or code.
You describe a task, the agent works on it in a workspace of files, and it reaches only the internet sites your
administrator allows. This guide describes the web app as it is today. Labels in **bold** are the words on the screen.

| Page | Content |
|---|---|
| [Tasks](tasks.md) | Start a task, follow the agent's work, stop a run, change the model, the environment or how much the agent thinks |
| [Files, changes and context](files-and-changes.md) | Attach files, browse the workspace, review what each run changed, and see what the agent loaded |
| [Workspaces](workspaces.md) | Keep, reuse, copy, rename and delete the files your tasks work on |
| [Keys for web services](keys.md) | Add a key for a service your tasks call, name it, replace or delete it, use shared keys, and read what a task says when it uses one |
| [Sharing](sharing.md) | Share a workspace with other people, and who can see what |
| [Channels](channels.md) | Work with other people and your tasks' agents in a shared log: post, propose, vote and take on to-dos |
| [The desktop](desktop.md) | Give a task a screen, watch the agent work on it, take over to sign in, replay its steps, and what is kept |
| [Watchers and task messages](watchers-and-task-messages.md) | Let a task wait for something and wake itself, see and stop its watchers, and let your tasks message each other with files |
| [Helpers](helpers.md) | Ask a task to lead helpers for work that splits, follow them, step in, and stop them (when your administrator has turned helpers on) |

The sidebar starts with **New task**, **Workspaces** and **Channels**, then lists your tasks by when you last used
them; your account is at its foot, with the Account menu. The button beside the product name (or the [ key) narrows
it to icons, and pointing at an icon shows its name. On a phone, the menu button at the top left opens the same list.

The app follows your browser's language; **Language** in the Account menu changes it. **Theme**, in Settings ›
Account, chooses **System**, **Light** or **Dark**. The agent's own answers are
not translated. For settings that only an administrator can change, see the
[administrator's guide](../admin-guide/README.md).

## Signing in
<!-- Tests: WEB-U-575, WEB-E2E-166, WEB-U-583, WEB-U-584, WEB-U-585, WEB-E2E-168. -->
Sign in with your email and password. If you have forgotten your password, the sign-in page says what to do: "Forgot
your password? Ask your administrator for a reset link." Open the link they send you: it shows your email and asks for
a new password twice (at least 12 characters, not your email or a common password). **Set password** then takes you
back to sign in, which says "Your password is changed. Sign in with the new one." You are signed out everywhere else.
A link works once and for a limited time; if it says it can't be used, ask for a new one. Nothing is emailed, so
afterwards your account page (Settings › Account) says that your password was changed with a reset link, who made it
and when, until you choose **Dismiss**.

You are the administrator, and there is no other one to ask? One command on the computer the agent is installed on makes
the link: [Get back in as the administrator](../admin-guide/settings-people.md#get-back-in-as-the-administrator).

To change your password while you know it, open Settings › Account and go to **Password**: enter your current password
and the new one twice, then choose **Change password**. The page says "Your password was changed. You’re signed out
everywhere else." You stay signed in where you are; every other browser and device where you were signed in has to
sign in again with the new password.
