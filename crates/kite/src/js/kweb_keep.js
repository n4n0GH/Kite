// Tells Kite of text typed into a form of a page kweb shows and not sent, which would be
// lost by unloading its tab (qml/KwebPage.qml; WebTab's keepLoadedReason). QtWebEngine's
// pages say the same through the bridge's forms script. (Of sound the engine tells itself.)
//
// Runs in Kite's own world of the page and its frames, as each document is made. Says "d"
// when there is some and "-" when there no longer is, also as the document is left; and a
// page (no frame) "n" as it is made, new: what was said for the one before it is over then.
// Only listeners that run when something is typed: nothing is looked at otherwise.
(() => {
  'use strict';
  if (globalThis.__kiteKeep) return;
  globalThis.__kiteKeep = true;

  let said = false;
  let dirty = false;
  function say(now) {
    if (now === said) return;
    said = now;
    __kwebPost('kite-keep', now ? 'd' : '-');
  }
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
    say(dirty);
  }, { capture: true, passive: true });
  addEventListener('submit', () => { dirty = false; say(false); }, { capture: true, passive: true });
  // (Left, and perhaps kept to be gone back to.)
  addEventListener('pagehide', () => say(false), { passive: true });
  addEventListener('pageshow', () => say(dirty), { passive: true });
  if (window.top === window) __kwebPost('kite-keep', 'n');
})();
