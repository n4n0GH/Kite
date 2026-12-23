// Picture-in-picture in the pages kweb shows: there the engine gives the video alone to
// Kite's small window (docs/kweb.md), and this only knows the document's videos. It runs in
// every frame, so that a player embedded from another site is offered too: each document
// tells of the video it would show, and the browser picks one (KwebPage.showVideoApart) and
// calls __kitePip.toggle() there.
(function () {
  'use strict';
  if (globalThis.__kitePip) return;
  const area = (v) => { const r = v.getBoundingClientRect(); return r.width * r.height; };
  const big = (v) => { const r = v.getBoundingClientRect(); return r.width >= 160 && r.height >= 90 && getComputedStyle(v).visibility !== 'hidden'; };
  // Playing ones first, then the biggest.
  function pick() {
    const all = Array.from(document.querySelectorAll('video')).filter((v) => v.readyState >= 1 && v.videoWidth > 0 && big(v));
    all.sort((a, b) => (a.paused - b.paused) || area(b) - area(a));
    return all[0] || null;
  }
  let told = 'none';
  function tell() {
    const v = pick();
    const now = v ? (v.paused ? 'paused ' : 'playing ') + Math.round(area(v)) : 'none';
    if (now === told) return;
    told = now;
    kitePluginSend({ cmd: 'kwebVideo', video: v ? { playing: !v.paused, area: Math.round(area(v)) } : null });
  }
  // The page itself says at once that it is another one (before a frame of it can tell of a
  // video): what the page before had is forgotten.
  const begin = () => { told = 'none'; if (window === top) kitePluginSend({ cmd: 'kwebVideo', video: null }); };
  begin();
  let soon = 0;
  const tellSoon = () => { clearTimeout(soon); soon = setTimeout(tell, 100); };
  for (const type of ['play', 'pause', 'loadedmetadata', 'emptied', 'resize']) document.addEventListener(type, tellSoon, true);
  // (Back to a page that was kept: nothing of it has changed, and the browser has forgotten it.)
  addEventListener('pageshow', (e) => { if (e.persisted) { begin(); tellSoon(); } });
  const start = () => { tell(); setTimeout(tell, 2000); };
  document.readyState === 'loading' ? document.addEventListener('DOMContentLoaded', start, { once: true }) : start();
  Object.defineProperty(globalThis, '__kitePip', { value: { toggle: () => { const v = pick(); return !!v && __kwebPictureInPicture(v); } } });
})();
