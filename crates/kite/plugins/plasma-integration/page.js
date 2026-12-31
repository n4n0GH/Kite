// What this frame is playing, for the desktop's media controls (PlasmaWindow.qml).
// page-world.js adds what only the page's own world can see (QtWebEngine); in kweb's
// pages that comes from kweb itself: the session's metadata from the page's own object,
// the actions it handles and doing them from the world's __kwebMediaActions and
// __kwebMediaAction, so nothing of the page's is changed; and kweb calls __kwebMediaHeard
// for what no listener here hears of (below). Reports say how things
// stand, whole: the browser works out what changed, and keeps the position running.
(function () {
  'use strict';
  if (globalThis.__kitePlasma || !KITE_PLUGIN_SETTINGS.mediaControls) return;
  const frame = Math.random().toString(36).slice(2);
  // Under this much is a notification sound, not something to control.
  const SHORTEST = 8;
  // The position it reports is worked out from there, so it should not drift far.
  const AGAIN_MS = 10000;
  const WATCHING = ['play', 'playing', 'pause', 'ended', 'waiting', 'seeked', 'ratechange', 'durationchange', 'loadedmetadata', 'volumechange', 'emptied'];

  let current = null;
  let session = { title: '', artist: '', album: '', art: '', actions: [] };
  const KWEB = typeof __kwebMediaActions === 'function' && typeof __kwebMediaAction === 'function';

  // The biggest picture on offer (as page-world.js picks it).
  function art(list) {
    let best = '', size = -1;
    for (const a of Array.from(list || [])) {
      const n = parseInt(String(a.sizes || '')) || 0;
      if (n > size && a.src) { size = n; best = String(a.src); }
    }
    try { return best ? new URL(best, location.href).href : ''; } catch (e) { return ''; }
  }
  // kweb: the session as it is now.
  function kwebSession() {
    try {
      const m = navigator.mediaSession && navigator.mediaSession.metadata;
      session = {
        title: m ? String(m.title || '') : '', artist: m ? String(m.artist || '') : '', album: m ? String(m.album || '') : '',
        art: m ? art(m.artwork) : '', actions: Array.from(__kwebMediaActions() || []).map(String),
      };
    } catch (e) {}
  }
  let reported = false;
  let soon = 0;
  let again = 0;

  // A muted clip decorating the page isn't what the user is listening to.
  function worthControlling(el) {
    if (el.muted || el.volume === 0) return false;
    return el.duration === Infinity || el.duration >= SHORTEST;
  }
  function state() {
    if (KWEB) kwebSession();
    const el = current;
    return {
      title: session.title, artist: session.artist, album: session.album, art: session.art || el.poster || '',
      src: el.currentSrc || '', playing: !el.paused && !el.ended,
      duration: Number.isFinite(el.duration) ? el.duration : null, position: el.currentTime || 0,
      rate: el.playbackRate, volume: el.volume, muted: el.muted,
      next: session.actions.includes('nexttrack'), previous: session.actions.includes('previoustrack'),
    };
  }
  // Played outside the document (an Audio object): not being in it doesn't mean gone.
  const loose = new WeakSet();
  function send() {
    soon = 0;
    if (current && !current.isConnected && !loose.has(current)) current = Array.from(document.querySelectorAll('video, audio')).find((m) => !m.paused && worthControlling(m)) || null;
    clearTimeout(again);
    if (current) {
      reported = true;
      kitePluginSend({ cmd: 'media', frame, state: state() });
      if (!current.paused) again = setTimeout(send, AGAIN_MS);
    } else if (reported) {
      reported = false;
      kitePluginSend({ cmd: 'media', frame, state: null });
    }
  }
  // (Several of these come at once, as when something starts.)
  function schedule() {
    if (!soon) soon = setTimeout(send, 50);
  }
  function onMedia(e) {
    if (e.target instanceof HTMLMediaElement) heard(e.target);
  }
  function heard(el) {
    if (el !== current) {
      if (el.paused || !worthControlling(el)) return;
      current = el;
      // (Taken out of the page it pauses, which the document doesn't hear.)
      if (!KWEB) el.addEventListener('pause', onMedia);
    }
    schedule();
  }
  for (const name of WATCHING) document.addEventListener(name, onMedia, true);
  // kweb: the same of what isn't in the document itself (an Audio object, a video in a web
  // component), and with null that the page's session is another.
  if (KWEB) Object.defineProperty(globalThis, '__kwebMediaHeard', { value(el) {
    if (!el) { if (current) schedule(); return; }
    if (!el.isConnected && !el.paused) loose.add(el);
    heard(el);
  } });

  window.addEventListener('kite-plasma-session', (e) => {
    try { session = Object.assign(session, JSON.parse(e.detail)); } catch (error) { return; }
    if (current) schedule();
  });
  // Leaving the page. (From the back/forward cache it comes back as it was.)
  window.addEventListener('pagehide', () => {
    clearTimeout(soon);
    clearTimeout(again);
    soon = 0;
    if (reported) {
      reported = false;
      kitePluginSend({ cmd: 'media', frame, state: null });
    }
  });
  window.addEventListener('pageshow', (e) => { if (e.persisted && current) schedule(); });

  // The page's own way to do something, if it has one: its player keeps up that way.
  function pageDoes(action) {
    if (KWEB) kwebSession();
    if (!session.actions.includes(action)) return false;
    if (KWEB) __kwebMediaAction(action);
    else window.dispatchEvent(new CustomEvent('kite-plasma-do', { detail: action }));
    return true;
  }
  const play = () => { if (!pageDoes('play')) current.play().catch(() => {}); };
  const pause = () => { if (!pageDoes('pause')) current.pause(); };
  const COMMANDS = {
    play, pause,
    playPause: () => { if (current.paused || current.ended) play(); else pause(); },
    stop: () => { if (!pageDoes('stop')) current.pause(); },
    next: () => pageDoes('nexttrack'),
    previous: () => pageDoes('previoustrack'),
    seek: (by) => { current.currentTime = Math.max(0, current.currentTime + by); },
    setPosition: (to) => { current.currentTime = to; },
    setVolume: (volume) => { current.muted = false; current.volume = volume; },
    setRate: (rate) => { current.playbackRate = rate; },
  };
  Object.defineProperty(globalThis, '__kitePlasma', { value: {
    command(forFrame, cmd, value) {
      if (forFrame === frame && current && Object.hasOwn(COMMANDS, cmd)) COMMANDS[cmd](value);
    },
  } });
})();
