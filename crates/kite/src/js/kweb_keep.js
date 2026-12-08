// Tells Kite what of a page kweb shows would be lost by unloading its tab: sound that
// is playing, and text typed into a form and not sent (qml/KwebPage.qml; WebTab's
// keepLoadedReason). QtWebEngine's pages say the same through the engine (audible) and
// the bridge's forms script; kweb's have neither.
//
// Runs in Kite's own world of the page and its frames, as each document is made. Says
// two letters when either changes ("a" or "-" for sound, "d" or "-" for typed text), and
// once at the start, so a new document takes the old one's place. Only listeners that
// run when something plays or is typed: nothing is looked at otherwise.
(() => {
  'use strict';
  if (globalThis.__kiteKeep) return;
  globalThis.__kiteKeep = true;

  let said = '';
  let dirty = false;
  // The media elements that play with sound.
  const sounding = new Set();
  function say() {
    const now = (sounding.size > 0 ? 'a' : '-') + (dirty ? 'd' : '-');
    if (now === said) return;
    said = now;
    __kwebPost('kite-keep', now);
  }
  // (Media events don't bubble: caught on the way down.)
  const media = e => {
    const m = e.target;
    if (!(m instanceof HTMLMediaElement)) return;
    if (!m.paused && !m.ended && !m.muted && m.volume > 0) sounding.add(m);
    else sounding.delete(m);
    say();
  };
  for (const type of ['playing', 'pause', 'ended', 'volumechange', 'emptied'])
    addEventListener(type, media, { capture: true, passive: true });
  // Typed, unsent text, as the bridge's forms script has it for QtWebEngine's pages:
  // a field that differs from what it came with, or anything typed into an editable
  // element. Trusted events only.
  addEventListener('input', e => {
    const t = e.target;
    if (!e.isTrusted || !(t instanceof Element)) return;
    const editable = t.isContentEditable || t.tagName === 'TEXTAREA' ||
      (t.tagName === 'INPUT' && !/^(checkbox|radio|range|color|file|button|submit|search)$/i.test(t.type));
    if (!editable) return;
    dirty = t.isContentEditable || Array.from(document.querySelectorAll('input, textarea'))
      .some(f => f.value && f.value !== f.defaultValue && f.type !== 'search' && f.type !== 'hidden');
    say();
  }, { capture: true, passive: true });
  addEventListener('submit', () => { dirty = false; say(); }, { capture: true, passive: true });
  say();
})();
