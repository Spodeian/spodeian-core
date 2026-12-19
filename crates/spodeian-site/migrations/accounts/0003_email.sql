-- An address proved by clicking a sign-in link. Unique, so a link finds one account.
ALTER TABLE users ADD COLUMN email TEXT;
CREATE UNIQUE INDEX users_email ON users (email);
