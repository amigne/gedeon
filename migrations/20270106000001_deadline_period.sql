-- Period of the upcoming deadlines chosen by the user on the home page, in days (issue #366).
-- NULL: never chosen, 30 days.
ALTER TABLE users ADD COLUMN deadline_days smallint CHECK (deadline_days IN (7, 30, 90, 365));
