// Transport for extension pages (moz-extension:// documents): talks to the
// Kite bridge object over QWebChannel in the main world.
(function (cfg) {
  'use strict';
  if (globalThis.browser && globalThis.browser.runtime && globalThis.browser.runtime.id === cfg.id) return;
  const ctx = 'p-' + Math.random().toString(36).slice(2) + Date.now().toString(36);
  // Qt's WebChannel only exists in top-level documents. Extension pages in
  // sub-frames (e.g. an extension UI iframe inside a web page) talk to Kite
  // through their own origin instead (see crates/kite/src/rpc.rs).
  const inFrame = window !== top;
  const rawFetch = globalThis.fetch.bind(globalThis);
  const pending = new Map();
  let nextId = 1, kite = null, api = null;
  const queue = [];
  const rpc = (method, argsJson, id) => rawFetch('/__kite__/rpc', { method: 'POST', cache: 'no-store', body: JSON.stringify({ token: cfg.token, ctx, method, args: JSON.parse(argsJson), callId: id }) })
    .catch((e) => { const p = pending.get(id); if (p) { pending.delete(id); p.reject(new Error('Extension API unavailable: ' + e.message)); } });
  // (Calls made while Kite waits for an answer of this page's: api_core.js, callWhileAsked.)
  const usually = (m) => (inFrame ? rpc(m[0], m[1], m[2]) : kite ? kite.call(cfg.token, ctx, m[0], m[1], m[2]) : queue.push(m));
  const send = (m) => { if (!api || !api.callWhileAsked(ctx, m)) usually(m); };
  const transport = {
    call(method, args) {
      return new Promise((resolve, reject) => {
        const id = nextId++;
        const m = [method, JSON.stringify(args), id];
        pending.set(id, { resolve, reject, m });
        send(m);
      });
    },
    // What came back over that connection: a reply, or a call that has to go the usual way.
    answered(d) {
      if (d.again === undefined) return onDeliver(JSON.stringify(d));
      const p = pending.get(d.again);
      if (p && p.m) usually(p.m);
    },
  };
  api = __kiteMakeAPI(cfg, transport);
  const def = (k, v) => Object.defineProperty(globalThis, k, { value: v, writable: true, configurable: true });
  def('browser', api.browser);
  def('chrome', api.chrome);
  __kiteInstallCorsShim((m, ...a) => transport.call(m, a).then((v) => { if (v && v.__kiteError) throw new Error(v.__kiteError); return v; }));

  function onDeliver(json) {
    let d; try { d = JSON.parse(json); } catch (e) { return; }
    if (d.kind === 'reply' && d.ctx === ctx) {
      const p = pending.get(d.callId); if (!p) return;
      pending.delete(d.callId);
      d.ok ? p.resolve(d.value) : p.reject(new Error(d.error));
    } else if (d.kind === 'deliver' && d.ctxs.includes(ctx)) {
      api.dispatch(d.payload);
    }
  }
  // The extension's settings, where they aren't meant for a tab of their own.
  const isSettingsPage = () => {
    if (!cfg.optionsPage) return false;
    const its = new URL('/' + cfg.optionsPage, location.origin);
    return its.pathname === location.pathname && its.search === location.search;
  };
  // Firefox shows such a page within its list of add-ons, as tall as it is, and scrolls around it:
  // what the page hides because it doesn't fit (`overflow: hidden`) can be reached there. In a
  // window or a tab the page has to scroll itself. (Looked at when its size changes, which is also
  // when its styles arrive.)
  function letItScroll() {
    if (!document.body) { addEventListener('DOMContentLoaded', letItScroll, { once: true }); return; }
    const root = document.documentElement, body = document.body;
    const hides = (v) => v === 'hidden' || v === 'clip';
    const sizes = new ResizeObserver(() => {
      const r = getComputedStyle(root), b = getComputedStyle(body);
      if (!hides(r.overflowY) && !hides(b.overflowY)) return;
      sizes.disconnect();
      const across = hides(r.overflowX) || hides(b.overflowX) ? 'hidden' : 'auto';
      if (hides(b.overflowY)) body.style.setProperty('overflow', 'visible', 'important');
      root.style.setProperty('overflow', across + ' auto', 'important');
    });
    sizes.observe(root); sizes.observe(body);
  }
  let ready = false, loaded = document.readyState === 'complete';
  const maybeReady = () => { if (ready && loaded && cfg.kind === 'background') transport.call('_.ready', []).catch(() => {}); };
  addEventListener('load', () => { loaded = true; maybeReady(); });
  function init() {
    new QWebChannel(qt.webChannelTransport, (ch) => {
      kite = ch.objects.kite;
      kite.deliver.connect(onDeliver);
      cfg.kind = kite.viewKind || cfg.kind;
      if (cfg.kind === 'options' || (cfg.kind === 'tab' && isSettingsPage())) letItScroll();
      const reg = nextId++;
      pending.set(reg, { resolve: () => {}, reject: () => {} });
      kite.call(cfg.token, ctx, '_.register', JSON.stringify([{ kind: cfg.kind, url: location.href, frameId: window === top ? 0 : 1 }]), reg);
      for (const m of queue.splice(0)) send(m);
      ready = true; maybeReady();
    });
  }
  async function pollLoop() {
    for (;;) {
      try {
        const r = await rawFetch('/__kite__/poll?ctx=' + encodeURIComponent(ctx), { cache: 'no-store' });
        if (r.status === 403 || r.status === 404) return;
        for (const msg of await r.json()) onDeliver(JSON.stringify(msg));
      } catch (e) {
        await new Promise((res) => setTimeout(res, 1000));
      }
    }
  }
  if (inFrame) {
    // Start polling before registering so nothing is missed.
    pollLoop();
    const reg = nextId++;
    pending.set(reg, { resolve: () => {}, reject: () => {} });
    rpc('_.register', JSON.stringify([{ kind: 'frame', url: location.href, frameId: 1 }]), reg);
    ready = true;
  } else (function wait(n) {
    if (globalThis.qt && qt.webChannelTransport) init();
    else if (n < 400) setTimeout(() => wait(n + 1), 5);
    else console.error('[Kite] extension API transport unavailable');
  })(0);
  addEventListener('pagehide', () => {
    // sendBeacon only supports http(s); a keepalive fetch outlives the page too.
    if (inFrame) rawFetch('/__kite__/rpc', { method: 'POST', cache: 'no-store', keepalive: true, body: JSON.stringify({ token: cfg.token, ctx, method: '_.unregister', args: [], callId: 0 }) }).catch(() => {});
    else if (kite) kite.call(cfg.token, ctx, '_.unregister', '[]', 0);
  });
  // window.close() closes an extension's popup, sidebar, options window or tab, as in Firefox and
  // Chrome. (The engine lets a page close itself only while it has no history: not after the
  // first step of a popup that moves from screen to screen within one page.)
  if (!inFrame) window.close = () => { transport.call('_.close', []).catch(() => {}); };
  // Escape closes a popup, as in Firefox, unless the page took the key for itself. (Asked of the
  // page: the engine doesn't hand an unused Escape back to Kite as it does other keys.)
  addEventListener('keydown', (e) => {
    if (cfg.kind === 'popup' && e.key === 'Escape' && !e.isComposing) setTimeout(() => { if (!e.defaultPrevented) window.close(); });
  });
})(__KITE_CFG__);
