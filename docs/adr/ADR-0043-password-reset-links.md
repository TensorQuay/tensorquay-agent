# ADR-0043: A forgotten password is reset with a one-time link from an administrator or the host

## Status

Proposed on 14 Dec 2026. The Product Owner decided the direction the same day: an administrator makes a one-time reset
link, as an invitation is made, and an administrator who has forgotten their own password makes one on the machine
where the agent is installed. The design note [A forgotten password](../design/password-reset.md) sets out the
options, the industry practice and the plan. Planned for 18.6.0.

## Date

2026-12-14

## Context

- A person changes their own password on the account page, which needs the current one (GW-I-124).
- The only other way is the host command `tqa-gateway reset-password` (GW-I-390). The new password goes in on standard
  input, from a release checkout, with `docker compose exec`. Whoever helps chooses or sees the password.
- The installation sends no email: no crate has a mail client, and `gateway.toml` has no mail settings. Invitations are
  links an administrator sends themselves (migration 0025): a 32-byte random token whose SHA-256 alone is stored,
  single use, expiring, revocable, behind the login limiter, with one answer for every unusable token.
- The gateway relays every page with `Referrer-Policy: same-origin` (`web/headers.rs`), and the pages' CSP loads
  nothing from another origin, so a token in a page's address doesn't reach another site.

## Decision

1. **A reset link is an invitation for an existing account.** The token is 32 random bytes (`token::mint_url_safe`),
   and only its SHA-256 is stored, in a new table `password_resets`:
   - `id`, `user_id`;
   - `token_hash`, unique;
   - `created_by` (NULL for the host);
   - `created_at`, `expires_at`, `used_at`, `revoked_at`.

   A partial unique index allows one live link per person, and making a new link revokes the old one in the same
   transaction.
2. **Expiry:** `[limits] reset_hours`, 24 by default, from 1 to 168.
3. **Who makes one:**
   - An administrator, by session, for another enabled account: `POST /api/v1/users/{id}/password-reset` answers
     `{link, expires_at}` once.
   - A disabled account is 409, and the caller's own account is 409 `own_account` (the account page is for that).
   - `DELETE` on the same path revokes the live link.
   - Switching a person off revokes their live link for good: switching them on again doesn't bring it back.
   - Switching an administrator off, or making them a member, also revokes for good every live link they made for others.
     A link made on the host has no maker and stays good (GW-I-464).
   - `GET /api/v1/users` gains `reset_pending_until`, never a token.
4. **Using it:**
   - `POST /api/v1/password-resets/lookup` and `/accept` are public and counted by the login limiter. Every unusable
     token is `400 reset_invalid`: unknown, expired, used, revoked, the account disabled since, or made by someone who
     is no longer an enabled administrator.
   - Accept checks the password rules against the account's email before it uses up the link. Then one transaction:
     1. claims the link (`used_at` set only where it is still live);
     2. replaces the hash;
     3. deletes every session of the person;
     4. audits an account `replace` by the person whose item names the link's maker (`password_reset:<maker id>`, or
        `password_reset:host`), with no change to the audit table's constraints.
   - The person is not signed in: the sign-in page follows, saying the password is changed.
   - API tokens keep working, as after the two existing kinds of change.
5. **From the host:**
   - `tqa-gateway reset-link <email> [gateway.toml]` makes a link with no maker, prints `<public_origin>/reset/<token>`,
     and is audited as the gateway's own.
   - `deploy/install.sh --reset-password <email>` finds the installation, as `--microvms` does, and runs it in the
     gateway's container.
   - `reset-password` (standard input) stays, for scripts.
6. **Web:**
   - A `/reset/{token}` page.
   - **Reset password** in the row menu of Settings › People, with a dialog that shows the link once, how long it lasts
     and **Revoke**.
   - One line on the sign-in page: "Forgot your password? Ask your administrator for a reset link."
   - A one-time notice on the account page after a reset: who made the link, and when.
   - A line in the account page's Password section about the latest reset, with no dismiss and no expiry until a
     newer reset: "Your password was last reset by <email> on <date>.", or "Your password was last reset on the server
     on <date>." for a link made on the host.
7. **What is never kept or shown:** the token after the dialog, and any password. Logs carry the account's id only.

## Consequences

- A member who forgets their password is back in within minutes, through an administrator, without a terminal, and
  nobody else learns the new password. The only administrator recovers from the host with one command and the
  browser.
- An administrator can take over a member's account by resetting it, as in every comparable product. It is audited
  with their name, and the person finds their old password refused. Whoever used the link can dismiss the one-time
  notice, but not the Password section's line, which keeps saying who last reset the password and when until a newer
  reset (decided on 15 Dec 2026). The admin guide says so.
- A link pasted into the wrong place is bounded: 24 hours, single use, revoked by a newer one.
- Self-service by email stays out. If it is ever wanted, the gateway would send this same link.

## Links

- Tests: GW-I-431 to GW-I-434 and GW-I-440 to GW-I-442 (the gateway), INST-U-006 (the installer), WEB-U-574 and WEB-U-575 (the web), WEB-E2E-163
  (the real stack).
- GW-I-124 (a person's own change), GW-I-390 (the host's reset), GW-I-046 (Settings › People), migration 0025
  (invitations), ADR-0022 (the single public origin).
