-- Every choice of what a task leaves out (ADR-0048), as its journal has them: a runtime that loads a long task asks for all of
-- them at once, instead of reading the whole journal for them. Written with the event. No task of an earlier release has any.
CREATE TABLE left_out_choices (
    conversation_id uuid NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    seq bigint NOT NULL CHECK (seq > 0),
    parts jsonb NOT NULL CHECK (jsonb_typeof(parts) = 'array' AND jsonb_array_length(parts) <= 64),
    PRIMARY KEY (conversation_id, seq)
);

-- What stands before a long task's last summary, so that its runtime loads the task from there on. Made after the events are
-- stored, by one worker; a row that is late only costs time, and none is as good as one of another form. `head` is kept as
-- bytes: a person's text may hold a NUL.
CREATE TABLE task_heads (
    conversation_id uuid PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
    form integer NOT NULL,
    begin_seq bigint NOT NULL CHECK (begin_seq > 0),
    -- The last event read for it; a later one never gives way to an earlier one.
    through bigint NOT NULL CHECK (through >= begin_seq),
    head bytea NOT NULL,
    made_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- Whether a run is the task's own is asked at each of its model calls (found on 27 Dec 2026: 1.3 s at each in a task of 31,000
-- runs, read one after another from the oldest). Its start or its going on, by its id.
CREATE INDEX events_run_begun ON events (conversation_id, run_id) WHERE lifecycle IN ('run.started', 'run.resumed');

-- The few kinds of event that the gateway looks for in a task's whole journal, at each message and each round of its worker:
-- watchers, what is left out, and messages, for which one that is kept as a file has to be looked at. Without it each such
-- question read every event of the task (2 to 4 s in one of a million).
CREATE INDEX events_looked_for ON events (conversation_id, seq)
    WHERE frame->'event'->>'type' IN ('message.user', 'watcher.started', 'watcher.woke', 'watcher.ended', 'history.left_out')
       OR (frame IS NULL AND run_id IS NULL);
