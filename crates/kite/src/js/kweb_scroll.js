// Tells Kite where a page kweb shows is scrolled to and how long it is, for the scroll
// bars Kite draws over it (qml/KwebPage.qml): kweb's engine draws none of its own.
//
// Runs in Kite's own world of the page, as the document is made, in the page itself and
// not in its frames. Says something only when one of the numbers has changed, and looks
// only when there is a reason to: the page scrolled, the window or the page changed its
// size, the page finished loading.
//
// What scrolls is the page itself, or where the page doesn't, the box that takes its
// place: one that scrolls and covers much of the window (pdf.js's viewer, an app laid out
// in a box of its own height). Its place in the window is said too, for the bars to be
// drawn along it. Smaller boxes that scroll inside a page have no bars of Kite's.
(() => {
  'use strict';
  if (globalThis.__kiteScroll) return;
  globalThis.__kiteScroll = true;

  let said = '';
  let canvas = null;
  // The box that scrolls in the page's place, or null for the page itself.
  let scroller = null;
  const notIt = new WeakSet();
  globalThis.__kiteScrollTarget = () => (scroller && scroller.isConnected ? scroller : null);
  const pageScrolls = () => {
    const page = document.scrollingElement || document.documentElement;
    return !!page && (page.scrollHeight > innerHeight + 1 || page.scrollWidth > innerWidth + 1);
  };
  const large = el => {
    const r = el.getBoundingClientRect();
    return r.width * r.height >= 0.4 * innerWidth * innerHeight;
  };
  const scrolls = el => {
    const s = getComputedStyle(el);
    return /auto|scroll|overlay/.test(s.overflowY + ' ' + s.overflowX) &&
      (el.scrollHeight > el.clientHeight + 1 || el.scrollWidth > el.clientWidth + 1);
  };
  // From the middle of the window outwards, the first box that scrolls and is large.
  function find() {
    scroller = null;
    if (pageScrolls()) return;
    let el = document.elementFromPoint(innerWidth / 2, innerHeight / 2);
    for (; el && el !== document.documentElement && el !== document.body; el = el.parentElement) {
      if (scrolls(el) && large(el)) { scroller = el; return; }
    }
  }
  let width = 'auto', colour = '';
  let restyled = true;
  let asked = false;
  function say() {
    asked = false;
    const page = document.scrollingElement || document.documentElement;
    if (!page) return;
    if (scroller && (!scroller.isConnected || pageScrolls())) scroller = null;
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
    let now;
    if (scroller) {
      const r = scroller.getBoundingClientRect();
      now = [Math.round(scroller.scrollLeft), Math.round(scroller.scrollTop), scroller.scrollWidth, scroller.scrollHeight,
             scroller.clientWidth, scroller.clientHeight, width, colour,
             Math.round(r.left + scroller.clientLeft), Math.round(r.top + scroller.clientTop), scroller.clientWidth, scroller.clientHeight].join(' ');
    } else {
      now = [Math.round(window.scrollX), Math.round(window.scrollY), page.scrollWidth, page.scrollHeight,
             window.innerWidth, window.innerHeight, width, colour, 0, 0, window.innerWidth, window.innerHeight].join(' ');
    }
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

  // (Scroll events of boxes don't bubble: caught on the way down.)
  addEventListener('scroll', e => {
    const el = e.target;
    if (el instanceof Element && el !== scroller && el !== document.scrollingElement && el !== document.documentElement) {
      if (notIt.has(el)) return;
      if (pageScrolls() || !large(el) || !scrolls(el)) { notIt.add(el); return; }
      scroller = el;
    }
    soon();
  }, { passive: true, capture: true });
  const changed = () => { restyled = true; find(); soon(); };
  addEventListener('resize', changed, { passive: true });
  addEventListener('load', () => {
    changed();
    // (What fills its box late, as pdf.js does its pages, is looked for again.)
    setTimeout(changed, 600);
    setTimeout(changed, 2500);
  });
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
