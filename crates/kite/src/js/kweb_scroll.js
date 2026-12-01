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
  let canvas = null;
  let width = 'auto', colour = '';
  let restyled = true;
  let asked = false;
  function say() {
    asked = false;
    const page = document.scrollingElement || document.documentElement;
    if (!page) return;
    // What the page says of its scroll bars (`scrollbar-width`, `scrollbar-color`), which
    // for the page's own bars is what its root element has. The colour of the handle
    // comes first of the two; a canvas turns whatever notation it is in into numbers.
    // (Looked at when the page loads or changes its size, not at every scroll.)
    if (restyled) try {
      restyled = false;
      width = 'auto'; colour = '';
      const style = getComputedStyle(document.documentElement);
      width = style.scrollbarWidth || 'auto';
      const colours = style.scrollbarColor || 'auto';
      if (colours !== 'auto') {
        const thumb = colours.match(/^(?:[a-z-]+\([^()]*(?:\([^()]*\)[^()]*)*\)|[^\s]+)/i);
        if (thumb) {
          const context = (canvas || (canvas = document.createElement('canvas'))).getContext('2d');
          canvas.width = canvas.height = 1;
          context.clearRect(0, 0, 1, 1);
          context.fillStyle = thumb[0];
          context.fillRect(0, 0, 1, 1);
          colour = Array.from(context.getImageData(0, 0, 1, 1).data).join(',');
        }
      }
    } catch (e) {}
    const now = [Math.round(window.scrollX), Math.round(window.scrollY), page.scrollWidth, page.scrollHeight,
                 window.innerWidth, window.innerHeight, width, colour].join(' ');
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
  const changed = () => { restyled = true; soon(); };
  addEventListener('resize', changed, { passive: true });
  addEventListener('load', changed);
  document.addEventListener('DOMContentLoaded', () => {
    changed();
    // The page growing or shrinking (more of it loaded, something opened).
    if (typeof ResizeObserver === 'function') {
      const sizes = new ResizeObserver(changed);
      sizes.observe(document.documentElement);
      if (document.body) sizes.observe(document.body);
    }
  });
})();
