-- The time zone a person's browser last sent with a message (an IANA name such as Asia/Singapore), so their tasks know what
-- day it is where they are. NULL: none sent yet, and their tasks go by UTC. The gateway checks the name's shape; the database
-- only bounds it.
ALTER TABLE users ADD COLUMN time_zone text NULL
    CHECK (time_zone IS NULL OR char_length(time_zone) BETWEEN 1 AND 64);
