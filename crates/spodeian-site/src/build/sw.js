const CACHE_PREFIX = '__SITE_ID__-sw-';
const CACHE = '__SITE_ID__-sw-__BUILD_ID__';
const PRECACHE = /*__PRECACHE_URLS__*/ [];
const PRECACHED = new Set(PRECACHE.map((url) => new URL(url, self.location.origin).pathname));

// A name with its content's hash in it never changes: hex, or cargo-leptos's 22 base64url
// characters under /pkg/.
function isHashed(pathname) {
  return /\.[0-9a-f]{8,}\./i.test(pathname) || /^\/pkg\/.*\.[\w-]{22}\.\w+$/.test(pathname);
}

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(CACHE).then((cache) =>
      Promise.all(
        PRECACHE.map(async (url) => {
          // The HTTP cache may hold the last build's copy of an unhashed name.
          const response = await fetch(url, { cache: isHashed(url) ? 'default' : 'reload' });
          if (!response.ok) throw new Error(`${url}: ${response.status}`);
          // Hosts redirect /404.html, and a browser refuses a redirected response to a navigation.
          await cache.put(url, response.redirected ? new Response(response.body, response) : response);
        }),
      ),
    ),
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(
          keys
            .filter((k) => k.startsWith(CACHE_PREFIX) && k !== CACHE)
            .map((k) => caches.delete(k)),
        ),
      )
      .then(() => self.clients.matchAll({ type: 'window', includeUncontrolled: false }))
      .then((clients) => {
        for (const client of clients) {
          client.postMessage('update-ready');
        }
      }),
  );
});

self.addEventListener('fetch', (event) => {
  const { request } = event;
  if (request.method !== 'GET') return;

  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;
  if (url.pathname === '/api' || url.pathname.startsWith('/api/')) return;

  const navigation = request.mode === 'navigate';
  const hashed = !navigation && isHashed(url.pathname);
  // Only this build's cache: another may hold a different build of the same name.
  const cache = caches.open(CACHE);
  const cached = (options) => cache.then((c) => c.match(request, options));
  const fromNetwork = (store) =>
    fetch(request).then((response) => {
      if (store && response.status === 200) {
        const copy = response.clone();
        event.waitUntil(cache.then((c) => c.put(request, copy)));
      }
      return response;
    });

  if (hashed) {
    event.respondWith(cached().then((hit) => hit || fromNetwork(true)));
    return;
  }

  // Pages and code are network-first, so what loads together is from one build. Offline they come
  // from the precache, which stays as installed for the same reason.
  if (navigation || /\.(m?js|wasm|css)$/.test(url.pathname)) {
    event.respondWith(
      fromNetwork(!PRECACHED.has(url.pathname)).catch(async () => {
        let hit = await cached();
        if (!hit && navigation) {
          // A page does not change with its query, and /404.html would not hydrate at its URL.
          hit =
            (await cached({ ignoreSearch: true })) ||
            (await cache.then((c) => c.match('/404.html')));
        }
        return hit || Response.error();
      }),
    );
    return;
  }

  const network = fromNetwork(true);
  event.waitUntil(network.catch(() => {}));
  event.respondWith(cached().then((hit) => hit || network));
});
