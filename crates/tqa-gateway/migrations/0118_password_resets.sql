-- Password reset links (ADR-0043): an administrator, or the host, makes a single-use, expiring link for an existing
-- account. Only the token's SHA-256 is stored. created_by is NULL for a link made from the host.
CREATE TABLE password_resets (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users(id),
    token_hash bytea NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    created_by uuid REFERENCES users(id),
    created_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    expires_at timestamptz NOT NULL,
    used_at timestamptz,
    revoked_at timestamptz,
    CHECK (expires_at > created_at),
    CHECK (used_at IS NULL OR revoked_at IS NULL)
);
-- One live link per person; making a new one revokes the old one in the same transaction.
CREATE UNIQUE INDEX password_resets_live ON password_resets(user_id) WHERE used_at IS NULL AND revoked_at IS NULL;
CREATE INDEX password_resets_user_id ON password_resets(user_id);
CREATE INDEX password_resets_created_by ON password_resets(created_by);
-- After a reset the person is told once who made the link and when, until they dismiss it. The maker's email is copied as
-- it was at the reset (NULL: the reset was made on the host); a newer reset replaces both. Any session of the account can
-- dismiss the notice, the one made by whoever used the link too, so dismissing only marks it read: the maker and time stay
-- as the account's last reset (GW-I-440, GW-I-441).
ALTER TABLE users
    ADD COLUMN reset_notice_used_at timestamptz,
    ADD COLUMN reset_notice_maker_email text,
    ADD COLUMN reset_notice_read boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT users_reset_notice_whole CHECK (reset_notice_maker_email IS NULL OR reset_notice_used_at IS NOT NULL);
