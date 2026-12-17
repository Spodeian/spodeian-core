-- A member's public profile (spodeian_site::server::profiles). The published files can always
-- be rebuilt from these rows.
CREATE TABLE profiles (
  user_id TEXT PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
  handle TEXT NOT NULL,
  bio TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);
