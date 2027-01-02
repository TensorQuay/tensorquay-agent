-- Why a task's environment didn't start (protocol revision 19): one word beside the failed action's code, so that a page
-- opened later, and one after a restart, says what the open one was told. Empty for every earlier failure. The gateway has the
-- list of words (`StartCause`), and the database has none: a word it refused would leave its message waiting for ever.
ALTER TABLE idempotency ADD COLUMN execution_cause text CHECK (execution_cause ~ '^[a-z0-9_]{1,64}$');

-- Nor has it a list of the codes any more: a message whose task's environment is too old for what its person left out has one
-- of its own (ADR-0048), and a later version may have others.
ALTER TABLE idempotency DROP CONSTRAINT idempotency_execution_error_check;
ALTER TABLE idempotency ADD CONSTRAINT idempotency_execution_error_check
    CHECK (execution_error ~ '^[a-z0-9_]{1,64}$');
