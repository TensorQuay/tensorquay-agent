-- ADR-0043 (Consequences, decided on 15 Dec 2026): any session of the account can dismiss the reset notice, including
-- the one made by whoever used the link, so dismissing only marks it read. The maker and time stay as the account's
-- last reset, shown with no dismiss and no expiry until a newer reset replaces them (GW-I-441).
ALTER TABLE users ADD COLUMN reset_notice_read boolean NOT NULL DEFAULT false;
