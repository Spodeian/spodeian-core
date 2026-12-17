// Removes what this site keeps in the browser for one account: everything named
// `{site}.u.{user}` or under it, in localStorage, IndexedDB and Cache Storage (plan §15.8).
// shortcut: another open tab of the site can write the account's data again; P12j's sign-in
// controls must tell other tabs to stop saving before this runs.
export async function forgetAccount(site, user) {
  const own = `${site}.u.${user}`;
  const mine = (name) => name === own || name.startsWith(`${own}.`);
  for (const key of Object.keys(localStorage)) {
    if (mine(key)) localStorage.removeItem(key);
  }
  for (const { name } of await indexedDB.databases()) {
    if (name && mine(name)) {
      await new Promise((resolve, reject) => {
        const request = indexedDB.deleteDatabase(name);
        // Blocked means another tab holds it open; it is deleted when that tab lets go.
        request.onsuccess = request.onblocked = () => resolve();
        request.onerror = () => reject(request.error);
      });
    }
  }
  for (const name of await caches.keys()) {
    if (mine(name)) await caches.delete(name);
  }
}
