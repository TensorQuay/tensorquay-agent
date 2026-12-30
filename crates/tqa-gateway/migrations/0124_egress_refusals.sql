-- The sites that the network list, or another rule of the proxy, refused to a task's commands (ADR-0035 §3's amendment), so that
-- a page opened later still tells them. Beside the task's history, not in it: only its runtime numbers events. The host is the
-- one the program asked for, never an address it resolved to; never a path, a query or a header. No task of an earlier release
-- has any.
CREATE TABLE egress_refusals (
    id uuid PRIMARY KEY,
    conversation_id uuid NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    -- The run that was open; null for a process left behind.
    run_id text,
    host text NOT NULL CHECK (octet_length(host) BETWEEN 1 AND 253),
    port integer NOT NULL CHECK (port BETWEEN 1 AND 65535),
    reason text NOT NULL CHECK (reason IN ('not_listed', 'private', 'disabled', 'internal_forbidden', 'internal_unconfigured',
        'internal_unverified', 'key_over_plain_http')),
    first_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE NULLS NOT DISTINCT (conversation_id, run_id, host, port, reason)
);
CREATE INDEX egress_refusals_newest ON egress_refusals (conversation_id, first_at DESC, id DESC);
