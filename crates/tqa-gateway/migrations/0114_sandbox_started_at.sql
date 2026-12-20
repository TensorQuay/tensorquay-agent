-- When the sandbox a record stands for started: at its admission, and again whenever it is replaced (ARCHITECTURE
-- §4.4, reaper rule 1). Its lifetime counts from here across a restart of the gateway; created_at stays the record's
-- own time, which a replacement keeps. Records from before this column take the migration's time, so an upgrade ends
-- no sandbox early: each goes at most one lifetime later.
ALTER TABLE sandbox_instances ADD COLUMN started_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP;
