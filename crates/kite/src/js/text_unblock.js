// Selecting and copying text on pages that keep it from the user (isolated world, every frame,
// from document creation, so its listeners come before any of the page's; "web.unblockSelection").
//
//  * Copying a selection of the page's text goes past the page: it can neither cancel the copy
//    nor change what's copied ("Read more at …"). Ctrl+C for one too, for pages swallowing the key.
//    What a page copies itself, by a button of its own, it hears of and makes up as it likes.
//  * A page that stops its text being selected (user-select: none, or cancelling selectstart or
//    the button going down) selects after all when the user clearly means to: by dragging across
//    text, or double-clicking a word. The text it was stopped on stays selectable from then on.
//
// The page's text is text an element holds itself, outside anything to click, drag or type in:
// apps that keep their controls from being selected (sliders, drag handles, lists of rows) and
// editors keep doing so, and their own copying.
(function () {
  'use strict';
  if (globalThis.__kiteTextUnblock) return;
  globalThis.__kiteTextUnblock = true;

  const CONTROLS = 'a[href], button, input, select, textarea, label, summary, option, video, audio, canvas, svg, iframe, embed, object, [draggable="true"], [contenteditable]:not([contenteditable="false"]), [role="button"], [role="link"], [role="tab"], [role="menuitem"], [role="option"], [role="slider"], [role="scrollbar"], [role="separator"], [role="checkbox"], [role="radio"], [role="switch"], [role="treeitem"], [role="gridcell"], [role="row"], [role="listbox"], [role="application"]';
  const elementOf = (n) => (n && n.nodeType === 1 ? n : n && n.parentElement);
  const editable = (n) => { const el = elementOf(n); return !!el && (el.isContentEditable || !!el.closest('input, textarea')); };
  const ownText = (el) => [...el.childNodes].some((n) => n.nodeType === 3 && n.data.trim() !== '');
  // The element of the page's text at an event's target, or null.
  function pageText(target) {
    const el = elementOf(target);
    if (!el || !ownText(el) || el.closest(CONTROLS)) return null;
    return el;
  }
  // The selection, when it's of the page's text (not in a field or editor).
  function textSelection() {
    const s = getSelection();
    if (!s || s.isCollapsed || !s.rangeCount || editable(s.anchorNode) || editable(s.focusNode)) return null;
    return s.toString().trim() ? s : null;
  }

  // (All listeners go in at the start, though each is a little time on every such event a
  // page sends itself: put in later they'd come after the page's own on the window, which
  // could then cancel the key or the selection first.)

  // ---- copying ----
  // Right after a click or a key the page copies (document.execCommand), unless it's the key
  // for copying. With the context menu or Kite's own the user does.
  let acted = -Infinity;
  const isCopyKey = (e) => (e.ctrlKey || e.metaKey) && ['KeyC', 'KeyX', 'Insert', 'ControlLeft', 'ControlRight'].includes(e.code);
  window.addEventListener('click', (e) => { if (e.isTrusted) acted = e.timeStamp; }, true);
  window.addEventListener('contextmenu', (e) => { if (e.isTrusted) acted = -Infinity; }, true);
  window.addEventListener('keydown', (e) => { if (e.isTrusted) acted = isCopyKey(e) ? -Infinity : e.timeStamp; }, true);
  for (const type of ['copy', 'cut']) {
    window.addEventListener(type, (e) => {
      if (e.isTrusted && performance.now() - acted > 1000 && textSelection()) e.stopImmediatePropagation();
    }, true);
  }
  window.addEventListener('keydown', (e) => {
    if (!e.isTrusted || !(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || e.code !== 'KeyC') return;
    if (textSelection()) e.stopImmediatePropagation();
  }, true);

  // ---- selecting ----
  // The text the page kept from being selected, once the user went for it: selectable
  // from then on (from the outermost element making it unselectable).
  let sheet = null;
  function release(el) {
    // (In kweb, as in Firefox, what an element has from those around it is "auto" here.)
    let scope = null;
    for (let at = el; at; at = at.parentElement) {
      const value = getComputedStyle(at).userSelect;
      if (value === 'none') scope = at;
      else if (value !== 'auto' && value !== '') break;
    }
    if (!scope) return;
    scope.setAttribute('data-kite-selectable', '');
    if (!sheet || !sheet.isConnected) {
      sheet = document.createElement('style');
      sheet.textContent = '[data-kite-selectable], [data-kite-selectable] * { -webkit-user-select: text !important; user-select: text !important; }';
      (document.head || document.documentElement).appendChild(sheet);
    }
  }
  const caretAt = (x, y) => document.caretRangeFromPoint(x, y);

  // A press on the page's text: what a drag from it, or a double-click on it, should select.
  let press = null;   // {x, y, el, caret, far, manual}
  window.addEventListener('mousedown', (e) => {
    press = null;
    if (!e.isTrusted || e.button !== 0 || e.ctrlKey || e.metaKey || e.altKey) return;
    const el = pageText(e.target);
    if (el) press = { x: e.clientX, y: e.clientY, el, caret: caretAt(e.clientX, e.clientY), manual: false };
  }, true);
  // Started on the page's text, a selection isn't the page's to cancel.
  window.addEventListener('selectstart', (e) => {
    if (e.isTrusted && press && elementOf(e.target) && press.el.contains(elementOf(e.target))) e.stopImmediatePropagation();
  }, true);
  window.addEventListener('dragstart', () => { press = null; }, true);
  window.addEventListener('mousemove', (e) => {
    if (!press || !(e.buttons & 1)) { press = null; return; }
    if (!press.manual) {
      if (Math.abs(e.clientX - press.x) + Math.abs(e.clientY - press.y) < 8) return;
      // Dragged across text, and nothing is being selected: the page stops it.
      const s = getSelection();
      if (!s || !s.isCollapsed || !press.caret) { press = null; return; }
      // (A quick pointer comes this far with its first move, and the engine selects by a move
      // only after the page has heard of it. Selecting now, too, would make it a drag of that.)
      if (!press.far) { press.far = true; return; }
      release(press.el);
      press.manual = true;
    }
    // (This time by hand: the press that began it went by without selecting.)
    const to = caretAt(e.clientX, e.clientY);
    if (to) getSelection().setBaseAndExtent(press.caret.startContainer, press.caret.startOffset, to.startContainer, to.startOffset);
  }, true);
  window.addEventListener('mouseup', () => { press = null; }, true);
  window.addEventListener('dblclick', (e) => {
    if (!e.isTrusted || e.button !== 0) return;
    const el = pageText(e.target);
    const s = getSelection();
    if (!el || !s || !s.isCollapsed) return;
    const at = caretAt(e.clientX, e.clientY);
    if (!at) return;
    release(el);
    s.collapse(at.startContainer, at.startOffset);
    s.modify('move', 'backward', 'word');
    s.modify('extend', 'forward', 'word');
  }, true);
})();
