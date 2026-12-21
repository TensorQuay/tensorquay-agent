-- How much the agent thinks, chosen per task (ADR-0047): one of the task's route's allowed reasoning levels, or NULL
-- for the route's default. Existing tasks read NULL, so an upgrade changes no request. The gateway checks the level
-- against the route; the database only bounds it.
ALTER TABLE conversations ADD COLUMN reasoning_level text NULL
    CHECK (reasoning_level IS NULL OR char_length(reasoning_level) BETWEEN 1 AND 64);
