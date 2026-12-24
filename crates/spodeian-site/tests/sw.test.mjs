// The kit's service worker against a fake network and Cache API: `node --test`.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const ORIGIN = 'https://site.example';
const template = readFileSync(new URL('../src/build/sw.js', import.meta.url), 'utf8');
const absolute = (request) => new URL(request.url ?? request, ORIGIN).href;

/** One origin: what the host serves now, and every cache the browser holds. */
function browser(files) {
  const world = { files, offline: false, stores: new Map(), requests: [] };

  const fetch = async (request, init) => {
    if (world.offline) throw new TypeError('offline');
    const { pathname } = new URL(absolute(request));
    world.requests.push([pathname, init?.cache]);
    const redirected = pathname === '/404.html';
    const body = world.files[redirected ? '/404' : pathname];
    const response = new Response(body ?? 'missing', { status: body === undefined ? 404 : 200 });
    // A real Response can't be built redirected.
    if (redirected) Object.defineProperty(response, 'redirected', { value: true });
    return response;
  };

  const open = async (name) => {
    const entries = world.stores.get(name) ?? new Map();
    world.stores.set(name, entries);
    return {
      put: async (request, response) => void entries.set(absolute(request), response),
      addAll: async (urls) => {
        for (const url of urls) entries.set(absolute(url), await fetch(url));
      },
      match: async (request, options) => {
        const wanted = absolute(request);
        const bare = (url) => (options?.ignoreSearch ? url.split('?')[0] : url);
        for (const [url, response] of entries) {
          if (bare(url) === bare(wanted)) return response.clone();
        }
      },
    };
  };
  const caches = {
    open,
    keys: async () => [...world.stores.keys()],
    delete: async (name) => world.stores.delete(name),
    match: async (request, options) => {
      for (const name of world.stores.keys()) {
        const hit = await (await open(name)).match(request, options);
        if (hit) return hit;
      }
    },
  };

  /** Installs a worker for `build` and returns how it answers a request. */
  world.install = async (build, precache) => {
    const source = template
      .replaceAll('__SITE_ID__', 'site')
      .replace('__BUILD_ID__', build)
      .replace('/*__PRECACHE_URLS__*/ []', JSON.stringify(precache));
    const listeners = {};
    const self = {
      location: new URL(ORIGIN),
      addEventListener: (type, listener) => (listeners[type] = listener),
    };
    new Function('self', 'caches', 'fetch', source)(self, caches, fetch);
    const emit = async (type, event) => {
      const waits = [];
      let reply;
      listeners[type]({
        ...event,
        waitUntil: (p) => waits.push(p),
        respondWith: (p) => (reply = p),
      });
      const response = await reply;
      await Promise.all(waits);
      return response;
    };
    await emit('install', {});
    return async (path, mode = 'no-cors') => {
      const request = { url: ORIGIN + path, method: 'GET', mode };
      const response = await emit('fetch', { request });
      assert.equal(response.redirected, false, path);
      return response.type === 'error' ? 'network error' : response.text();
    };
  };
  return world;
}

const build = (v) => ({
  '/': `home ${v}`,
  '/about': `about ${v}`,
  '/404': `not found ${v}`,
  '/pkg/web.js': `js ${v}`,
  '/pkg/web.wasm': `wasm ${v}`,
  '/kit.css': `css ${v}`,
});
const PRECACHE = ['/', '/about', '/404.html', '/pkg/web.js', '/pkg/web.wasm', '/kit.css'];
const CODE = ['/pkg/web.js', '/pkg/web.wasm', '/kit.css'];

test('after a deploy, a new page never gets the old code', async () => {
  const world = browser(build(1));
  const get = await world.install('a', PRECACHE);
  world.files = build(2);
  assert.equal(await get('/', 'navigate'), 'home 2');
  for (const path of CODE) assert.match(await get(path), / 2$/, path);
});

test('offline, the old worker still serves one whole build', async () => {
  const world = browser(build(1));
  const get = await world.install('a', PRECACHE);
  world.files = build(2);
  await get('/', 'navigate');
  for (const path of CODE) await get(path);
  world.offline = true;
  assert.equal(await get('/', 'navigate'), 'home 1');
  for (const path of CODE) assert.match(await get(path), / 1$/, path);
});

test('the install skips the HTTP cache for unhashed names only', async () => {
  const hashed = '/pkg/web.Rx4mUqdLrl_Ot0gC7oc-tA.wasm';
  const world = browser({ ...build(1), [hashed]: 'wasm' });
  await world.install('a', ['/pkg/web.js', hashed]);
  assert.deepEqual(world.requests, [
    ['/pkg/web.js', 'reload'],
    [hashed, 'default'],
  ]);
});

test('a hashed name is served from the cache without asking the network', async () => {
  const names = ['/pkg/web.Rx4mUqdLrl_Ot0gC7oc-tA.js', '/logo.0123abcd.svg'];
  const world = browser(Object.fromEntries(names.map((name) => [name, 'first'])));
  const get = await world.install('a', []);
  for (const name of names) await get(name);
  world.files = {};
  world.requests = [];
  for (const name of names) assert.equal(await get(name), 'first', name);
  assert.deepEqual(world.requests, []);
});

test('offline, a query gets its page and an unknown address the 404 page', async () => {
  const world = browser(build(1));
  const get = await world.install('a', PRECACHE);
  world.offline = true;
  assert.equal(await get('/about?from=mail', 'navigate'), 'about 1');
  assert.equal(await get('/nowhere', 'navigate'), 'not found 1');
  assert.equal(await get('/nowhere.js'), 'network error');
});

test('offline, a visited page that was not precached is served', async () => {
  const world = browser({ ...build(1), '/u/alice': 'alice' });
  const get = await world.install('a', PRECACHE);
  await get('/u/alice', 'navigate');
  world.offline = true;
  assert.equal(await get('/u/alice', 'navigate'), 'alice');
});

test('another cache on the origin is never read', async () => {
  const world = browser(build(2));
  world.stores.set('old-worker', new Map([[`${ORIGIN}/about`, new Response('about 0')]]));
  const get = await world.install('a', PRECACHE);
  world.offline = true;
  assert.equal(await get('/about', 'navigate'), 'about 2');
});

test('other files answer from the cache and refresh behind it', async () => {
  const world = browser({ '/photo.jpg': 'first' });
  const get = await world.install('a', ['/photo.jpg']);
  world.files = { '/photo.jpg': 'second' };
  assert.equal(await get('/photo.jpg'), 'first');
  assert.equal(await get('/photo.jpg'), 'second');
});
