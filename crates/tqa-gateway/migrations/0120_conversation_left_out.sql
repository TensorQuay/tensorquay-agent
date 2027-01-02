-- What the person left out of their task when they went back to an earlier point (ADR-0048): the list of parts, each
-- {"from", "through"} by event sequence, in the journal's order. NULL: the task never had a choice, and its turns carry
-- none. An empty list: everything was brought back, which the task's runtime has to be told. The gateway checks the list;
-- the database only bounds it.
ALTER TABLE conversations ADD COLUMN left_out jsonb NULL
    CHECK (left_out IS NULL OR (jsonb_typeof(left_out) = 'array' AND jsonb_array_length(left_out) <= 64));
