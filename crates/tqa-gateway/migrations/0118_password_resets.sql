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
