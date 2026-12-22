-- ADR-0043 (Web): after a password reset with a link, the person is told once who made the link and when, until they
-- dismiss it. The maker's email is copied as it was at the reset (NULL: the link was made on the host); a newer reset
-- replaces both.
ALTER TABLE users
    ADD COLUMN reset_notice_used_at timestamptz,
    ADD COLUMN reset_notice_maker_email text,
    ADD CONSTRAINT users_reset_notice_whole CHECK (reset_notice_maker_email IS NULL OR reset_notice_used_at IS NOT NULL);
