-- Where the current sandbox's watchers begin in the task's journal (ADR-0042 section 6, review of #272). A sandbox
-- that is lost, or gone when the gateway starts, leaves its record to its replacement, and the record keeps its
-- created_at (the lifetime counts from it), so the ended sandbox's watcher.started events still counted as running:
-- listed on the task's page, keeping the replacement's slot, and told about again at its end. When the gateway reads
-- an ended sandbox's watchers to tell the task, it sets this to the journal's last sequence; only later watcher events
-- count. 0, every existing record's value, leaves the created_at window as it was.
ALTER TABLE sandbox_instances ADD COLUMN watchers_after bigint NOT NULL DEFAULT 0;
