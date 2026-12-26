// Transport for content scripts: runs in the extension's own isolated world
// and talks to the Kite bridge world through DOM events whose names contain
// the extension's secret token (unknown to the page and to other extensions).
//
// The bridge only exists in the top frame. In sub-frames, content scripts
// call the runtime through the extension's own origin instead (POST
// moz-extension://<uuid>/__kite__/rpc and /poll, see crates/kite/src/rpc.rs),
// authenticated by the token in the request body.
(function (cfg) {
  'use strict';
  if (globalThis.__kiteAPI) return;
  const UP = 'kite-up-' + cfg.token, DOWN = 'kite-down-' + cfg.token;
  const ctx = 'c-' + Math.random().toString(36).slice(2) + Date.now().toString(36);
  const pending = new Map();
  let nextId = 1;
  const doc = document;
  const inFrame = window !== top;
  // kweb tells which frame this is and which one it is in. QtWebEngine doesn't; a random
  // number is unique enough per tab.
  const known = typeof globalThis.__kwebFrame === 'number';
  const frameId = known ? globalThis.__kwebFrame : inFrame ? 1 + Math.floor(Math.random() * 0x3fffffff) : 0;
  const parentFrameId = known ? globalThis.__kwebParentFrame : inFrame ? 0 : -1;
  const rpcBase = 'moz-extension://' + cfg.uuid + '/__kite__/';
  const rawFetch = globalThis.fetch.bind(globalThis);
  // The top frame's origin tells Kite which tab this frame is in.
  const topOrigin = inFrame && location.ancestorOrigins && location.ancestorOrigins.length ? location.ancestorOrigins[location.ancestorOrigins.length - 1] : '';
  // A page shown by kweb (Kite's own engine) has neither: there a script's world has a
  // line to Kite of its own, `__kwebPost`, which the page can neither call nor listen
  // to, and Kite answers by calling `__kiteDown` in this world (KwebPage.qml).
  const kwebPost = typeof globalThis.__kwebPost === 'function' ? globalThis.__kwebPost : null;
  const post = (path, body, keepalive) => rawFetch(rpcBase + path, { method: 'POST', cache: 'no-store', credentials: 'omit', keepalive: !!keepalive, body: JSON.stringify(Object.assign({ token: cfg.token, ctx }, body)) });
  const send = kwebPost ? (method, args, id) => { kwebPost('kite-ext', JSON.stringify({ token: cfg.token, ctx, method, args, id })); } : inFrame
    ? (method, args, id) => post('rpc', { method, args, callId: id, top: topOrigin }).catch((e) => {
      // The POST only delivers the call; its result comes through the poll.
      // A failed POST usually means the frame is being torn down (e.g. an ad
      // frame navigating away), and the runtime got the call anyway, so
      // don't fail it (or retry it) right away: wait for the reply, like
      // Chrome/Firefox leave calls from dying frames unanswered.
      setTimeout(() => {
        const p = pending.get(id); if (p) { pending.delete(id); p.reject(new Error('Extension API unavailable: ' + e.message)); }
      }, 10000);
    })
    : (method, args, id) => doc.dispatchEvent(new CustomEvent(UP, { detail: JSON.stringify({ ctx, method, args, id }) }));
  const transport = {
    call(method, args) {
      return new Promise((resolve, reject) => { const id = nextId++; pending.set(id, { resolve, reject }); send(method, args, id); });
    },
  };
  const api = __kiteMakeAPI(cfg, transport);
  function onDown(d) {
    if (d.kind === 'reply' && d.ctx === ctx) {
      const p = pending.get(d.callId); if (!p) return;
      pending.delete(d.callId);
      d.ok ? p.resolve(d.value) : p.reject(new Error(d.error));
    } else if (d.kind === 'deliver' && d.ctxs.includes(ctx)) api.dispatch(d.payload);
  }
  doc.addEventListener(DOWN, (e) => {
    let d; try { d = JSON.parse(e.detail); } catch (x) { return; }
    onDown(d);
  });
  let polling = false;
  async function pollLoop() {
    polling = true;
    while (polling) {
      try {
        const r = await post('poll', {});
        if (r.status === 403 || r.status === 404) return;
        for (const d of await r.json()) onDown(d);
      } catch (e) {
        await new Promise((res) => setTimeout(res, 1000));
      }
    }
  }
  // Remember the element a context menu was opened on (menus.getTargetElement).
  doc.addEventListener('contextmenu', (e) => { globalThis.__kiteLastContextTarget = e.target; }, true);
  Object.defineProperty(globalThis, '__kiteAPI', { value: api });
  // (How Kite finds the document a script of the extension's is for: WebTab.runInContext.)
  Object.defineProperty(globalThis, '__kiteCtx', { value: ctx });
  Object.defineProperty(globalThis, 'browser', { value: api.browser, writable: true, configurable: true });
  Object.defineProperty(globalThis, 'chrome', { value: api.chrome, writable: true, configurable: true });
  if (kwebPost) {
    Object.defineProperty(globalThis, '__kiteDown', { value: (json) => { let d; try { d = JSON.parse(json); } catch (x) { return; } onDown(d); } });
    const register = () => send('_.register', [{ kind: 'content', url: location.href, frameId, parentFrameId }], 0);
    register();
    addEventListener('pagehide', () => send('_.unregister', [], 0));
    // (A page gone back to may be the one that was left, kept whole, with this script in it.)
    addEventListener('pageshow', (e) => { if (e.persisted) register(); });
  } else if (inFrame) {
    // Start polling before registering so nothing is missed.
    pollLoop();
    send('_.register', [{ kind: 'content', url: location.href, frameId }], 0);
    addEventListener('pagehide', () => { polling = false; post('rpc', { method: '_.unregister', args: [], callId: 0 }, true).catch(() => {}); });
  } else {
    send('_.register', [{ kind: 'content', url: location.href, frameId: 0 }], 0);
    addEventListener('pagehide', () => send('_.unregister', [], 0));
  }
})(__KITE_CFG__);
