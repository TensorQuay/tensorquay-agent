-- A watcher's lines that wait after a failed run (ADR-0048, section 14): a state of its own, 'waiting', beside 'queued'.
-- Queued work starts a sandbox and holds a place; these lines do neither until a run has ended well, their time has come
-- or their person says so, and then they are queued like any message.
ALTER TABLE idempotency DROP CONSTRAINT idempotency_execution_status_check;
ALTER TABLE idempotency ADD CONSTRAINT idempotency_execution_status_check
    CHECK (execution_status IN ('queued','waiting','sending','delivered','failed','cancelled'));
CREATE INDEX idempotency_waiting ON idempotency(conversation_id,ordinal) WHERE execution_status='waiting';
