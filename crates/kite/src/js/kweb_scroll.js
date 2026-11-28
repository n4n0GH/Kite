// Tells Kite where a page kweb shows is scrolled to and how long it is, for the scroll
// bars Kite draws over it (qml/KwebPage.qml): kweb's engine draws none of its own.
//
// Runs in Kite's own world of the page, as the document is made, in the page itself and
// not in its frames. Says something only when one of the numbers has changed, and looks
// only when there is a reason to: the page scrolled, the window or the page changed its
// size, the page finished loading.
(() => {
  'use strict';
  if (globalThis.__kiteScroll) return;
  globalThis.__kiteScroll = true;

  let said = '';
  let asked = false;
  function say() {
    asked = false;
    const page = document.scrollingElement || document.documentElement;
    if (!page) return;
    const now = [Math.round(window.scrollX), Math.round(window.scrollY), page.scrollWidth, page.scrollHeight,
                 window.innerWidth, window.innerHeight].join(' ');
    if (now === said) return;
    said = now;
    __kwebPost('kite-scroll', now);
  }
  // Once for a frame, however often the page scrolls in it.
  function soon() {
    if (asked) return;
    asked = true;
    requestAnimationFrame(say);
  }

  addEventListener('scroll', soon, { passive: true });
  addEventListener('resize', soon, { passive: true });
  addEventListener('load', soon);
  document.addEventListener('DOMContentLoaded', () => {
    soon();
    // The page growing or shrinking (more of it loaded, something opened).
    if (typeof ResizeObserver === 'function') {
      const sizes = new ResizeObserver(soon);
      sizes.observe(document.documentElement);
      if (document.body) sizes.observe(document.body);
    }
  });
})();
