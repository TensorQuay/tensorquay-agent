# Sharing

<!-- Tests: WEB-U-023, WEB-U-025, GW-I-461. -->
You share workspaces, not tasks. Your tasks, with their messages and the agent's work, stay yours.

## Share a workspace
On the **Workspaces** page, choose **Share** on a workspace you own. Enter the email address of a person with an
account on this installation and choose their **Access**:

| Access | They can |
|---|---|
| **Can view** | Copy it, and open the files in the copy |
| **Can edit** | Start their own tasks on it, open its files there, and copy it |

The **Members** list shows who has access; change a person's access there, or choose **Remove** to take it away. A
shared workspace shows **Shared** with the number of people on its card.

## Take access away
When you choose **Remove**, or change **Can edit** to **Can view**, that person's tasks on the workspace stop within a
few seconds: a run that is going is stopped, messages that wait are withdrawn, and their agents read and change nothing
there any more. A file that their agent was writing at that moment may be left half written, and what it changed before
stays as it is. Their tasks and messages stay theirs to read, but a new message is refused until you choose **Can edit**
for them again. Then their next message works as before; nothing from before goes out by itself.

With **Can view** they can still open the files in the tasks they already have on it, and copy the workspace. If the
workspace runs in a microVM, opening the files works only while a task of someone who can edit it has its sandbox
running.

People you share with never see your tasks, and you never see theirs. They see the files, which include anything your
tasks wrote there. Anyone with **Can edit** can change the files through their own tasks, so make a copy of the
workspace first if you want to keep a version nobody else changes.

Treat everything your tasks have done in a shared workspace as visible to the people you share it with, also what
**Files** doesn't show, such as older messages of a long task. If they must not know it, share a new workspace that
holds only the files they need.

## What administrators can see
An administrator can see that a task exists and its details (owner, dates, environment, model and state), but not its
content. Opening another person's task shows **Private task** with those details only.

## Inviting people
Only an administrator can create accounts. They send an invitation link; opening it shows **Join** with the role you
are invited as. If the page says the link is not valid, it may have expired or been used already: ask your
administrator for a new one.
