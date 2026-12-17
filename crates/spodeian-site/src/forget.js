// What this site keeps in the browser for one account: everything named `{site}.u.{user}` or
// under it, in localStorage, IndexedDB and Cache Storage (plan §15.8).
//
// Another open tab of the site may still be writing the account's data when it signs out
// there. So every write goes through `saveForAccount`, and `forgetAccount` first marks the
// account as signed out (`{site}.out.{user}`, the time, kept outside the account's own names
// so it survives the removal): a write that started before is finished first, and one asked
// for afterwards by a tab that learned of the member before the sign-out is refused. Both
// hold a Web Lock on the account's name, so the two cannot interleave across tabs.
// shortcut: the times are this computer's clock, so a clock set back by more than the gap
// between learning of the member and signing out lets one stale write through; a server
// session counter would close that, if it ever matters.

const own = (site, user) => `${site}.u.${user}`;
const out = (site, user) => `${site}.out.${user}`;
const locked = (name, mode, work) =>
  navigator.locks ? navigator.locks.request(`sk-${name}`, { mode }, work) : work();

// Removes the account's local data, after marking it signed out so other tabs stop writing it.
export async function forgetAccount(site, user) {
  const name = own(site, user);
  const mine = (key) => key === name || key.startsWith(`${name}.`);
  await locked(name, "exclusive", async () => {
    localStorage.setItem(out(site, user), String(Date.now()));
    for (const key of Object.keys(localStorage)) {
      if (mine(key)) localStorage.removeItem(key);
    }
    for (const { name: db } of await indexedDB.databases()) {
      if (db && mine(db)) {
        await new Promise((resolve, reject) => {
          const request = indexedDB.deleteDatabase(db);
          // Blocked means another tab holds it open; it is deleted when that tab lets go.
          request.onsuccess = request.onblocked = () => resolve();
          request.onerror = () => reject(request.error);
        });
      }
    }
    for (const cache of await caches.keys()) {
      if (mine(cache)) await caches.delete(cache);
    }
  });
}

// Runs `write` (which may be async) and answers `true`, unless the member signed out of `site`
// in this browser at or after `since`: then it answers `false` and writes nothing. `since` is
// `Date.now()` taken just before the tab asked who is signed in (`/api/v1/me`), not after the
// answer came, so a sign-out the answer raced with still counts.
export async function saveForAccount(site, user, since, write) {
  return locked(own(site, user), "shared", async () => {
    const ended = Number(localStorage.getItem(out(site, user)) || 0);
    if (ended >= since) return false;
    await write();
    return true;
  });
}
