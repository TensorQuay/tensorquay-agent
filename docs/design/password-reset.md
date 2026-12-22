# A forgotten password: reset links made by an administrator, or from the host

**Status:** proposed, 14 Dec 2026; ADR-0043 (Proposed) and its TEST-PLAN rows (GW-I-431 to GW-I-434, INST-U-006,
WEB-U-574, WEB-U-575, WEB-E2E-163) are written. The product owner agreed to the direction on 14 Dec 2026: an administrator makes a
one-time reset link, in the same way as an invitation, and an administrator who has forgotten their own password makes
one on the machine where the agent is installed. This note proposes how to build it. Once it is accepted, it becomes
ADR-0043 and its TEST-PLAN rows, before any code (DEV-GUIDELINES §1). Target release: 18.6.0.
**Asked for:** the product owner, 14 Dec 2026: "if [someone] forgot [their] password, how? We don't have a centralized
way to allow a user to find or reset it on their own."

## 1. What exists today (read in the code, origin/main 85ca41bd3)

- **A person's own change:** `POST /api/v1/auth/password` (GW-I-124, `auth/endpoints.rs` and `auth/accounts.rs`). It needs the current
  password, counts against the login limiter, and ends the person's other sessions (`DELETE FROM sessions WHERE
  user_id=$1 AND token_hash<>$2`).
- **From the host:** `tqa-gateway reset-password <email> [gateway.toml]` (GW-I-390, `main.rs`, `auth/reset.rs`).
  - It reads the new password from standard input, never from an argument.
  - It refuses a disabled account and a password the rules refuse (`policy::validate_password`: at least 12
    characters, not the email, not a common password).
  - In one transaction it replaces the hash, deletes every session, and audits the change as the gateway's own
    (`settings::audit_system("account", id, "replace")`).
  - API tokens keep working.
  - The admin guide documents it (People › Reset a password) as a `docker compose exec` with the password piped in.
- **Invitations** (`auth/invitations.rs`, migration 0025), the model for this feature:
  - A 32-byte random token (`token::mint_url_safe`, OsRng, base64url), of which only the SHA-256 is stored.
  - Expiry from `[limits] invitation_hours` (168 by default, 1 to 720).
  - Single use; an administrator can revoke one.
  - The public lookup and accept endpoints sit behind the login limiter and give every unusable token the same
    `invitation_invalid` answer.
  - The link is shown once, at `/join/{token}`.
  - Nothing is emailed: the installation has no mail settings at all.
- **Settings › People** (`settings/UsersSettings.tsx`, `auth/users.rs`, GW-I-046): invite, list invitations, change
  a role, disable or enable an account. Disabling ends the person's sessions. The last enabled administrator can be
  neither demoted nor disabled. **An administrator has no way to help someone who forgot their password**, short of
  the host command.
- **Referrer and content policy:** the gateway adds `Referrer-Policy: same-origin` to every page it relays
  (`web/headers.rs`), and the pages' Content-Security-Policy loads nothing from another origin (`default-src 'self'`,
  `form-action 'self'`). A token in a page's address therefore never reaches another site, which is what OWASP's
  `no-referrer` advice protects against. Checked on a running 18.4 stack: `/login` and `/join/…` send both headers.

So a member who forgets their password must find whoever runs the server, and that person needs a terminal, a
release checkout and a password typed into a pipe. For a small company that's too hard, and the person who
helps ends up choosing, or seeing, the new password.

## 2. Industry practice (checked 14 Dec 2026)

| Product | What an administrator does | From the host |
|---|---|---|
| authentik | **Directory › Users › Create recovery link**: the dialog shows a link to copy | `ak create_recovery_key <validity> <user>` prints a recovery link ([docs](https://docs.goauthentik.io/troubleshooting/login/)) |
| Gitea / Forgejo | sets a new password; `--must-change-password` makes the person choose their own at next sign-in | `gitea admin user change-password --username … --password …` ([source](https://git.fb1.uni-bremen.de/davrot/forgejo_backup/src/branch/forgejo/cmd/admin_user_change_password.go)) |
| Immich | edit user › Reset password: a temporary password, changed at next sign-in ([docs](https://immich.app/docs/administration/user-management)) | `immich-admin reset-admin-password` prints a new password ([docs](https://docs.immich.app/administration/server-commands)) |

The [OWASP Forgot Password Cheat Sheet](https://cheatsheetseries.owasp.org/cheatsheets/Forgot_Password_Cheat_Sheet.html)
says a reset token must be:
- "Randomly generated using a cryptographically safe algorithm"
- "Sufficiently long to protect against brute-force attacks"
- "Stored in a secure manner"
- "Linked to an individual user"
- "Single use and expire after an appropriate period"

It also says:
- "Don't automatically log the user in" after the reset.
- Invalidate the person's sessions.
- The reset page should send `Referrer-Policy: no-referrer`.
- "Return a consistent message for both existent and non-existent accounts."

The lesson: products that run on a company's own machine don't depend on email for recovery. They give the
administrator a link or a temporary password, and the host a command. A link beats a temporary password because the
helper never learns the password and no "must change" state is needed.

## 3. Options

1. **An administrator makes a one-time reset link** (as authentik does, and as our invitations already work), and
   the host makes one too. *Recommended.* It reuses the invitation design, nobody but the person learns the password,
   and it works offline.
2. **An administrator sets a temporary password** that must be changed at the next sign-in (Gitea, Immich). The
   helper knows the password and sends it in a chat, and every sign-in path needs a new state. Not recommended.
3. **Self-service "Forgot password?" by email.** This needs mail settings, a working mail server and an address
   reachable from outside, all of which most installations lack. The product sends no email today: no crate has a
   mail client and `gateway.toml` has no mail settings (checked 14 Dec 2026), and invitations are links. Not now. If people ask, it can be added later on top of option 1's links: the gateway would email the same
   link instead of showing it.
4. **Security questions:** OWASP advises against them. Rejected.

## 4. What people see (option 1)

- **Settings › People** (administrators): each person's row menu gets **Reset password**.
  - A confirm dialog opens: "Make a reset link for ana@example.com? Anyone with the link can set this person's
    password, until it's used or expires. Send it only to them."
  - **Make link** shows the link once, with **Copy**, how long it lasts (24 hours by default), and a note that their
    current password keeps working until they use it.
  - The row then shows "Reset link waiting, expires …" with **Revoke**.
  - Making a new link revokes the earlier one.
  - It isn't offered for a disabled account (enable it first) or for your own (use your account page).
- **The reset page, `/reset/{token}`**, like the join page:
  - It shows the email, **New password** and **Confirm** fields with the same rules, and **Set password**.
  - Afterwards it goes to the sign-in page, which says "Your password is changed. Sign in with the new one." The
    person is not signed in automatically (OWASP).
  - An expired, used, revoked or unknown link gives one message: "This reset link can't be used. It may have expired
    or been used already. Ask your administrator for a new one."
- **The sign-in page** gets one quiet line: "Forgot your password? Ask your administrator for a reset link." It
  shows the same text to everyone, so it says nothing about which accounts exist.
- **After a reset:** the person's other sessions end, and the account page says once "Your password was changed
  with a reset link made by <administrator> on <date>." We send no email, so this is how the person learns of it.
  The notice can be dismissed, by whichever session reads it. The account page's Password section always shows "Your
  password was last reset by <email> on <date>." ("Your password was last reset on the server on <date>." for a link
  made on the host) from the same data, with no dismiss and no expiry until a newer reset, so whoever used the link
  can't hide it (decided on 15 Dec 2026).
- **From the host**, for an administrator who has forgotten their own password:
  - `deploy/install.sh --reset-password ana@example.com`, run from the release checkout with the installation's
    directory, as for the install.
  - It prints the link, which the administrator opens to choose the password in the browser.
  - It wraps the gateway's new `tqa-gateway reset-link <email> [gateway.toml]`.
  - The existing `reset-password` command (password on standard input) stays, for scripts.

## 5. How it works

- **Storage:** migration `password_resets`, with these columns:
  - `id`
  - `user_id` (references `users`)
  - `token_hash` (bytea, 32 bytes, unique)
  - `created_by` (references `users`; NULL means made from the host)
  - `created_at`, `expires_at`, `used_at`, `revoked_at`

  A partial unique index allows one live link per person. A new link revokes the old one in the same transaction.
  The expiry is `[limits] reset_hours`, 24 by default, from 1 to 168 (OWASP names no number; 24 hours suits a link
  sent by chat).
- **API**, in the shape of the invitation routes:
  - `POST /api/v1/users/{id}/password-reset` (administrator, session) answers `{link, expires_at}` once.
    - 409 for a disabled account; 409 `own_account` for the caller.
    - It is audited with the administrator as the actor; the token is never stored or logged.
  - `DELETE /api/v1/users/{id}/password-reset` (administrator) revokes the person's live link.
  - `GET /api/v1/users` adds `reset_pending_until` to each row, never a token.
  - `POST /api/v1/password-resets/lookup` and `/accept`: public, behind the login limiter, every unusable token
    answering `400 reset_invalid`.
    - Accept checks the password rules against the account's email **before** it uses up the link, so a weak password
      can be tried again.
    - Then one transaction does all of this:
      1. claims the link: `UPDATE … SET used_at=now() WHERE token_hash=$1 AND used_at IS NULL AND revoked_at IS NULL
         AND expires_at>now() RETURNING user_id`, so only one of two simultaneous accepts wins;
      2. checks that the account is still enabled;
      3. replaces the hash;
      4. deletes every session;
      5. audits it as an account `replace` by the person, naming the link's maker.
- **The person's notice** (decided on 15 Dec 2026, GW-I-440): accept's transaction also stores on the account when the
  link was used and the maker's email as it was then (none for a host link); a newer accept replaces both. Sign-in and
  `GET /api/v1/auth/me` carry it as `reset_notice` until the person dismisses it with
  `DELETE /api/v1/auth/me/reset-notice` (their own session, 204 even when there is none). Nothing of it is logged.
- **Who last reset it** (decided on 15 Dec 2026, GW-I-441): any session of the account can dismiss the notice,
  including the one made with the new password by whoever used the link. So dismissing only marks the notice read,
  and sign-in and `GET /api/v1/auth/me` also carry `last_reset`, the same maker and time, with no dismiss and no
  expiry; only a newer accept replaces it. The Password section shows it.
- **API tokens keep working**, as after today's two kinds of change. A person who suspects misuse revokes them on the
  account page, and an administrator can disable the account. The admin guide says so.
- **Host:**
  - `tqa-gateway reset-link` makes the row with `created_by` NULL, prints `<public_origin>/reset/<token>`, and is
    audited as the gateway's own.
  - `install.py --reset-password` finds the installation as `--microvms` does, then runs
    `docker compose … exec -T gateway /tqa-gateway reset-link <email> /etc/tqa/gateway.toml` and prints only its
    answer.
- **Web:**
  - a `/reset/[token]` page built from JoinForm's parts;
  - the row menu item and dialog in UsersSettings;
  - the sign-in line and the account page's one-time notice;
  - every string in all 10 locales.
  - The page gets the gateway's same-origin referrer policy and the CSP, as `/join` does. A test pins both headers
    on `/reset/…`.
- **Security review** before the merge (the adopted review process):
  - The link is a bearer credential: shown once, hashed at rest, single use, short-lived, and revoked by a newer
    link.
  - A rogue administrator could reset a member's password to read their tasks, as in every product above. That
    administrator could already disable the account. The reset is audited with their name, the person finds their
    old password refused, and the Password section keeps saying who last reset it, which a dismissal can't hide. This
    is stated in the admin guide.

## 6. Development plan

1. **ADR-0043 and the tests first.** ADR-0043 (accounts: reset links) and the TEST-PLAN rows below go into one docs PR.
   The planned guide text waits in `docs/planned/`.
2. **Gateway:**
   - the migration;
   - the four routes, with lookup and accept;
   - `reset-link`;
   - the users list field;
   - the OpenAPI document and the regenerated web protocol.

   Each row is red first, then green, then checked by mutation.
3. **Web:**
   - the reset page;
   - the People menu and dialog;
   - the sign-in line;
   - the account notice;
   - i18n.

   Unit tests and fake-front e2e for each.
4. **Install:** `install.py --reset-password`, with the deploy tests (Python) for a found and a missing installation,
   an unknown email, and a stopped gateway.
5. **Docs:**
   - admin guide, People › Reset a password, rewritten around the link, with the stdin command kept for scripts;
   - user guide, sign-in;
   - CHANGELOG.
6. **Verification on the final build** (the product owner's rule, 14 Dec 2026):
   - all gates;
   - real-stack e2e;
   - the real use cases below, on a fresh `deploy/install.sh` installation;
   - a screenshot gallery for the product owner.

Who does what: the technical lead does slices 1 and 6 and reviews every head. A developer implements slices 2 to 5, test-first.

### Tests (rows to add in slice 1)

- **Gateway, integration:**
  - Only an administrator makes a link: a member gets 403; a disabled account and your own account get 409.
  - The link is shown once and never listed.
  - Lookup and accept answer `reset_invalid` alike for unknown, expired, used and revoked tokens.
  - Accept sets the password, ends every session, and the link can't be used twice.
  - Two accepts at once: exactly one wins.
  - A weak password is refused, and the link still works afterwards.
  - A newer link revokes the older one.
  - An account disabled after its link was made can't use it.
  - The login limiter counts lookups and accepts.
  - The audit rows name the maker and the person, and never hold a token.
  - API tokens still work afterwards.
- **Host:**
  - `reset-link` prints the public origin's link, its row has no maker, and an unknown email exits non-zero with words.
  - `install.sh --reset-password` passes the email and prints only the link.
- **Web:** the dialog and its copy, revoke, the reset page's four states, the sign-in line, the one-time account
  notice, and the referrer and content policy headers on `/reset/…`.
- **E2E, fake front and real stack:**
  1. An administrator makes a link.
  2. A fresh browser opens it and sets a password.
  3. The person's old session is gone.
  4. They sign in with the new password.
  5. The used link is refused.

### Real use cases (on the final build, before the tag)

1. **A member on their phone forgot their password.** An administrator makes the link in Settings › People and sends
   it by chat. The member sets a new password on the phone and signs in. Their laptop session has ended.
2. **The only administrator forgot.** On the install machine: `deploy/install.sh --reset-password`, open the link, set
   the password, sign in, and the audit shows a reset from the host.
3. **A link sent to the wrong person:** revoked, and the page says it can't be used. An expired link says the same.
4. **A weak password:** refused in words. The link still works, and a good password then succeeds.

## 7. Size and risks

- About 2 to 3 days with one developer: the gateway about 1 day, the web about 1 day, install and docs half a day, and
  verification on the candidate.
- **Risk 1: a link pasted into a public place.** Mitigated: it lasts 24 hours, a newer link revokes it, it works once,
  and the dialog says to send it only to the person.
- **Risk 2: the host command on an installation that isn't running.** The command says so and exits non-zero.
- **Open for the product owner:** none; the direction is decided. The 24-hour default can be changed in
  `[limits] reset_hours`.
