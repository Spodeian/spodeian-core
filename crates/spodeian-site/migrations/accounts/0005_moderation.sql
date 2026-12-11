-- Reports, blocks and mutes, and removal of a profile by staff (spodeian_site::server::moderation).
ALTER TABLE profiles ADD COLUMN removed INTEGER NOT NULL DEFAULT 0;
CREATE UNIQUE INDEX profiles_handle ON profiles (handle);

CREATE TABLE reports (
  id TEXT PRIMARY KEY,
  reporter TEXT NOT NULL,
  handle TEXT NOT NULL,
  reason TEXT NOT NULL,
  at INTEGER NOT NULL,
  state TEXT NOT NULL
);
-- One open report per member and profile.
CREATE UNIQUE INDEX reports_once ON reports (reporter, handle) WHERE state = 'open' AND reporter <> '';

CREATE TABLE relations (
  user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  kind TEXT NOT NULL,
  handle TEXT NOT NULL,
  PRIMARY KEY (user_id, kind, handle)
);
