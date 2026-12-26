# Settings: people

## People
<!-- Tests: WEB-U-023, WEB-U-075, WEB-U-117, WEB-U-156, WEB-U-632, WEB-E2E-020, GW-I-462. -->
Accounts are created by invitation only. Nobody can sign up on their own.

### Invite someone
Choose **Invite**, enter the person's **Email** and choose a **Role**: **Member** or **Administrator**. The page shows
the **Invitation link**. Nothing is emailed: send the link to the person yourself. On an
installation at `http://localhost`, the link opens on that computer only, and the page says so: set up
[HTTPS](README.md#https-for-peoples-browsers) first. The link works once and expires on
the date shown. Opening it lets the person choose a password and join with the role you chose.

The **Invitations** list shows the invitations still open, **Pending**, and those **Expired** in the last week, so
one can be sent again. An accepted invitation's person is under **People**; revoked ones are no longer listed.
Revoking a pending invitation stops its link from working.

An invitation works only while the person who made it is an administrator. When you make them a **Member** or disable
their account, their pending invitations are revoked, and stay so if they become an administrator again. Invite again
those who should still join. People who have already joined keep their accounts.

### Manage people
The **People** list shows each account's email, **Role**, when they **Joined**, how many **Tasks** they have, and
whether the account is **Active** or **Disabled**.

- **Role:** choose it in the list; it changes at once. Your own role can't be changed here ("You can't change your
  own role. Another administrator can."), so the last administrator never steps down by mistake; the gateway also
  keeps at least one administrator active.
- An email shows whole, on one line where there is room, and breaks only after its @ or a dot.
- **Disable:** asks first, naming the email; the person is signed out at once and their API tokens stop working. Their
  agents stop within seconds: a run ends, and messages that waited are withdrawn. Nothing of theirs runs while they are
  disabled, not from a watcher, another task or a channel either. A message sent at the very moment you disable them may
  still start its sandbox, which runs nothing and is gone within seconds. Their tasks, files and workspaces stay, and
  colleagues' tasks in a workspace they shared go on. Your own row has no Disable.
  **Enable** lets them sign in again. Nothing from before goes on by itself: a task works again when they write to it,
  and an agent in a channel with the next post there.
- **Tasks:** opens the list of that person's tasks. Administrators see a task's details (owner, dates, environment,
  model and state), never its content.

### Change your own password
<!-- Tests: WEB-U-583, WEB-U-584, WEB-U-585, WEB-E2E-168. -->
Everyone, administrators included, changes their own password in Settings › Account, under **Password**: the current
password, then the new one twice, with the same rules as when choosing one (at least 12 characters, not the email or a
common password). **Change password** ends the person's sessions everywhere else and keeps the one they used; their API
tokens keep working. You don't need to make a reset link for someone who still knows their password.

### Reset a password
<!-- Tests: GW-I-431, GW-I-432, GW-I-434, GW-I-440, GW-I-464, INST-U-006, WEB-U-574, WEB-E2E-166. -->
When someone has forgotten their password, make them a reset link: in Settings › People, open the person's row menu
(⋯) and choose **Reset password…**, then **Make link**. The link is shown once, with **Copy** and when it expires (24
hours after it is made unless `[limits] reset_hours` says otherwise; see
[Settings: limits](settings-limits.md#password-reset-links-186)). Send it to the person yourself, as you would an
invitation; nothing is emailed. They open it, choose a new password twice and then sign in with it: you never see or
choose their password, and their current password keeps working until they use the link.

- The person's row says "Reset link waiting, expires …" until the link is used or ends. **Revoke reset link** in the
  row menu ends it; making a new link ends the earlier one, and so do disabling the account and any other change of
  the password.
- The links an administrator made for others end for good when that administrator is disabled or made a member. If
  someone still needs one, make them a new link.
- When it is used, the person's sessions end everywhere. Their API tokens keep working, as after any password change;
  if you suspect misuse, disable the account.
- Nothing is emailed, so the person's account page tells them that their password was changed with a reset link you
  made, and when, until they dismiss it. The change is in the audit with your name, never the link or the password.
- It isn't offered for a disabled account (enable it first) or on your own row.

### Get back in as the administrator
<!-- Tests: INST-U-006, GW-I-434. -->
You are an administrator, you can't sign in, and nobody else can make you a link. Whoever can use the computer the agent
is installed on can always get back in.

1. Check the address first. Browsers fill in an address and a password they saved, sometimes another account's, and the
   page then says only "Email or password is incorrect". Empty both fields, type them by hand, and look at the password
   with the eye. After ten tries in a minute, wait a minute.
2. Open a terminal on that computer, as the user who installed the agent, in the release's checkout. This line names the
   installation's folder: change it if yours isn't the default one, which `deploy/install.sh` printed as "Created …":

   ```sh
   export TQA_INSTALL_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/tensorquay"
   ```

3. Make the link, with the account's address in place of the example. If you don't know it any more, run the line as it is:
   when no active account uses the address, it names the administrators who can sign in and the line to run next.

   ```sh
   deploy/install.sh --reset-password ana@example.com --install-dir "$TQA_INSTALL_DIR"
   ```

4. Open the link in a browser, choose the new password, and sign in: the page then shows the account's address. If the browser offers to
   update the saved password, accept it: otherwise it goes on filling in the old one.

To have a second way in, invite another administrator in Settings › People, or a second address of your own.

The command prints a reset link for that account and nothing else, and changes nothing else. Open the
link in a browser and choose the new password. It says so plainly when no active account uses that email, when the
account is disabled (another administrator enables it in Settings › People), and when the gateway isn't running,
with the line that starts it. The link goes to no file; treat it as a password until it is used.

<!-- Tests: GW-I-390. -->
For scripts, and for an installation made by hand, the gateway's `reset-password` command sets a new password from the
host without a link. The new password is read from standard input, so it never shows in the process list or the shell's
history. Read it without echo first, then pipe it to the command, from the release's checkout (the gateway's program is
`/tqa-gateway` inside its container). The first line names the installation's folder: change it if yours isn't the
default one, which `deploy/install.sh` printed as "Created …":

```sh
export TQA_INSTALL_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/tensorquay"
read -rs -p 'New password: ' TQA_NEW_PASSWORD; echo
printf '%s\n' "$TQA_NEW_PASSWORD" | docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml \
  exec -T gateway /tqa-gateway reset-password ana@example.com /etc/tqa/gateway.toml
unset TQA_NEW_PASSWORD
```

Any other way of piping it in works too. Typing the password straight into the command instead would show it on the
screen. It must meet the same rules as a reset link's password: at least 12 characters, not the email or a common
password. The person's sessions end at once; their API tokens keep working. The command prints the account's email,
or why it refused: no active account uses that email, or the password is too weak. The change is recorded in the
audit as the gateway's own, never with the password.
