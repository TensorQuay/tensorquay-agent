-- A hand-back notice names what ended the Take over (ADR-0039 section 6, amended 19 Dec 2026): the page closed, the
-- sandbox ended (with why), access changed, or the screen stopped answering. socket_closed stays for stored rows only.
ALTER TABLE screen_notices DROP CONSTRAINT screen_notices_ended_check;
ALTER TABLE screen_notices ADD CONSTRAINT screen_notices_ended_check CHECK (ended IN ('hand_back', 'socket_closed',
    'page_closed', 'sandbox_ended', 'access_changed', 'bridge_lost', 'restart'));
ALTER TABLE screen_notices ADD COLUMN ended_why text
    CHECK (ended_why IN ('lost', 'environment_changed', 'other'));
ALTER TABLE screen_notices ADD CONSTRAINT screen_notices_ended_why_pair
    CHECK (COALESCE(ended = 'sandbox_ended', false) = (ended_why IS NOT NULL));
