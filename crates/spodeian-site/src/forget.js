// What this site keeps in the browser for one account: everything named `{site}.u.{user}` or
// under it, in localStorage, IndexedDB and Cache Storage (plan §15.8).
//
// Another open tab of the site may still be writing the account's data when it signs out
// there. So every write goes through `saveForAccount`, and `forgetAccount` marks the account
// as signed out (the time, in the IndexedDB database `{site}.out`, outside the account's own
// names): a write that started before is finished first, and one asked for afterwards by a
// tab that learned of the member before the sign-out is refused. Both hold a Web Lock on the
// account's name, so the two cannot interleave across tabs, and the mark is in IndexedDB
// because localStorage reaches tabs in other processes late.
// shortcut: account data in localStorage reaches other tabs late too, so a key written there
// just before a sign-out elsewhere can survive it; keep account data in IndexedDB or Cache
// Storage (§7.1 T1, T2).
// shortcut: without `navigator.locks` (Safari before 15.4, pages not on https) only writes
// asked for after the sign-out are refused; one already under way can land after the removal.
// shortcut: the times are this computer's clock, so a clock set back by more than the gap
// between learning of the member and signing out lets one stale write through.

const own = (site, user) => `${site}.u.${user}`;

// A sign-out waits this long for writes under way, then goes ahead without them.
const WAIT_MS = 10000;

async function locked(name, mode, work) {
  if (!navigator.locks) return work();
  let granted = false;
  const run = () => ((granted = true), work());
  // Browsers before AbortSignal.timeout wait for as long as it takes.
  const signal = mode === "exclusive" ? AbortSignal.timeout?.(WAIT_MS) : undefined;
  try {
    return await navigator.locks.request(`sk-${name}`, { mode, signal }, run);
  } catch (error) {
    if (granted || mode !== "exclusive") throw error;
    return work();
  }
}

const done = (request) =>
  new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });

// The `{site}.out` database: when each member last signed out in this browser.
async function signedOut(site, user, mark) {
  const open = indexedDB.open(`${site}.out`, 1);
  open.onupgradeneeded = () => open.result.createObjectStore("out");
  const db = await done(open);
  // Let another tab upgrade or delete it rather than wait on this one.
  db.onversionchange = () => db.close();
  try {
    const tx = db.transaction("out", mark ? "readwrite" : "readonly");
    const store = tx.objectStore("out");
    if (!mark) return (await done(store.get(user))) || 0;
    store.put(Date.now(), user);
    await new Promise((resolve, reject) => {
      tx.oncomplete = resolve;
      tx.onerror = tx.onabort = () => reject(tx.error);
    });
    return 0;
  } finally {
    db.close();
  }
}

// Removes the account's local data and marks it signed out, so other tabs stop writing it.
export async function forgetAccount(site, user) {
  const name = own(site, user);
  const mine = (key) => key === name || key.startsWith(`${name}.`);
  await locked(name, "exclusive", async () => {
    // Removed first, so a full quota cannot stop it; the mark follows whatever happens.
    try {
      for (const key of Object.keys(localStorage)) {
        if (mine(key)) localStorage.removeItem(key);
      }
      for (const { name: db } of await indexedDB.databases()) {
        if (db && mine(db)) {
          await new Promise((resolve, reject) => {
            const request = indexedDB.deleteDatabase(db);
            // Blocked means another tab holds it open; it is deleted when that tab lets go,
            // which a writer does at once if it closes on `versionchange`.
            request.onsuccess = request.onblocked = () => resolve();
            request.onerror = () => reject(request.error);
          });
        }
      }
      for (const cache of await caches.keys()) {
        if (mine(cache)) await caches.delete(cache);
      }
    } finally {
      await signedOut(site, user, true);
    }
  });
}

// Runs `write` and answers `true`, unless the member signed out of `site` in this browser at or
// after `since`: then it answers `false` and writes nothing. `since` is `Date.now()` taken just
// before the tab asked who is signed in (`/api/v1/me`), not after the answer came, so a
// sign-out the answer raced with still counts. `write` returns a promise that settles only once
// the write is finished (for IndexedDB, at the transaction's `complete`), and must not call
// `saveForAccount` or `forgetAccount` itself: a sign-out waits for it.
export async function saveForAccount(site, user, since, write) {
  return locked(own(site, user), "shared", async () => {
    if ((await signedOut(site, user, false)) >= since) return false;
    await write();
    return true;
  });
}
