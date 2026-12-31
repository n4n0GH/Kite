// The developer tools' side of a page kweb shows (qml/KwebDevTools.qml).
//
// Put into world 2 of the document when the tools are opened, and into each document
// the tab shows after that; never while they are closed. The world is the tools' own
// (its names and its JavaScript built-ins are not the page's), the DOM is the page's.
// The tools call the functions of `__kdt` with runJavaScript and get JSON text back;
// what happens by itself (an element picked, the DOM changed, a promise settled) is
// said with __kwebPost("kite-devtools", JSON), which the page can neither see nor write.
//
// Nothing here is added to the page's DOM: the box drawn around a node is the tools'
// own, over the page. What the page can notice is the listeners of the element picker
// while it is on, and the DOM observer's.
//
// A world keeps names apart, it is no wall (docs/kweb.md): nothing secret is kept here.
(function (g) {
  'use strict';
  const has = Object.prototype.hasOwnProperty;
  if (has.call(g, '__kdt')) return 'present';
  const post = g.__kwebPost;
  const win = window, doc = document;
  const ots = Object.prototype.toString;
  const attempt = (f, otherwise) => { try { return f(); } catch (e) { return otherwise; } };
  const say = m => { try { post('kite-devtools', JSON.stringify(m)); } catch (e) {} };
  const clip = (s, n) => s.length > n ? s.slice(0, n) + '…' : s;
  // Which document this is: a new one has a new world, and so a new token.
  const token = Math.random().toString(36).slice(2) + Date.now().toString(36);

  // (A page left is kept for Back, this with it: nothing is watched there meanwhile, and the
  // tools, if they are open as it is shown again, read it afresh. If they are not, what is
  // left here does nothing.)
  const onHide = () => { pick(false); observe(false); };
  const onShow = e => { if (e.persisted) say({ev: 'shown'}); };
  win.addEventListener('pagehide', onHide);
  win.addEventListener('pageshow', onShow);

  // ---- values: what the console shows ----
  // A value that can be opened is kept here under a number, with the object its
  // getters are to be called on (a prototype is opened for the object it belongs to).
  const objs = new Map();
  let nextObj = 1;
  function hold(v, receiver) {
    const id = nextObj++;
    objs.set(id, {v: v, r: arguments.length > 1 ? receiver : v});
    // (Not without end: the oldest go first.)
    if (objs.size > 20000) {
      let n = 5000;
      for (const k of objs.keys()) { objs.delete(k); if (--n <= 0) break; }
    }
    return id;
  }
  const tag = v => attempt(() => ots.call(v).slice(8, -1), 'Object');
  const isNode = v => attempt(() => typeof v.nodeType === 'number' && typeof v.nodeName === 'string' && 'ownerDocument' in v, false);
  function className(v) {
    return attempt(() => {
      const p = Object.getPrototypeOf(v);
      const d = p && Object.getOwnPropertyDescriptor(p, 'constructor');
      const c = d && d.value;
      return (c && typeof c.name === 'string' && c.name) || tag(v);
    }, 'Object');
  }
  function fnText(f) {
    const s = attempt(() => Function.prototype.toString.call(f), '');
    const name = attempt(() => typeof f.name === 'string' ? f.name : '', '');
    if (/^class\b/.test(s)) return 'class ' + name;
    if (!s || s.indexOf('[native code]') >= 0) return 'ƒ ' + name + '()';
    let head = s.split('{')[0].split('=>')[0].trim().replace(/^(async\s+)?function\s*\*?\s*/, '$1');
    if (!/\)$/.test(head) && !/^\(/.test(head) && head.indexOf('(') < 0) head = '(' + head + ')';
    return 'ƒ ' + clip(head, 100);
  }
  function nodeLabel(n) {
    return attempt(() => {
      const t = n.nodeType;
      if (t === 1) {
        let s = '<' + n.localName;
        const a = n.attributes;
        for (let i = 0; i < a.length && i < 6; i++) s += ' ' + a[i].name + '="' + clip(a[i].value, 40) + '"';
        return s + '>';
      }
      if (t === 3) return '#text ' + JSON.stringify(clip(n.nodeValue, 60));
      if (t === 8) return '<!--' + clip(n.nodeValue, 60) + '-->';
      if (t === 10) return '<!DOCTYPE ' + n.name + '>';
      if (t === 11) return n.host ? '#shadow-root' : '#document-fragment';
      return n.nodeName;
    }, 'Node');
  }
  // A node as the breadcrumbs and the box over the page name it: div#id.class
  function nodeName(n) {
    return attempt(() => {
      if (n.nodeType !== 1) return n.nodeType === 11 && n.host ? '#shadow-root' : n.nodeName;
      let s = n.localName;
      if (n.id) s += '#' + n.id;
      const c = (n.getAttribute('class') || '').trim();
      if (c) s += '.' + c.split(/\s+/).slice(0, 3).join('.');
      return clip(s, 60);
    }, 'node');
  }
  // In a word, for inside another value's description.
  function brief(v) {
    const t = typeof v;
    if (v === null) return 'null';
    if (t === 'undefined' || t === 'boolean') return String(v);
    if (t === 'number') return Object.is(v, -0) ? '-0' : String(v);
    if (t === 'bigint') return String(v) + 'n';
    if (t === 'string') return JSON.stringify(clip(v, 40));
    if (t === 'symbol') return attempt(() => Symbol.prototype.toString.call(v), 'Symbol()');
    if (t === 'function') return 'ƒ';
    return attempt(() => {
      if (isNode(v)) return nodeName(v);
      if (Array.isArray(v)) return 'Array(' + v.length + ')';
      const k = tag(v);
      if (k === 'Date') return attempt(() => Date.prototype.toISOString.call(v), 'Invalid Date');
      if (k === 'RegExp') return described(v, k);
      const c = className(v);
      return c === 'Object' ? '{…}' : c;
    }, '{…}');
  }
  function errorText(v) {
    return attempt(() => {
      const head = String(v.name || 'Error') + (v.message ? ': ' + v.message : '');
      const stack = typeof v.stack === 'string' ? v.stack.trim() : '';
      return stack ? head + '\n' + stack.split('\n').map(l => '    ' + l).join('\n') : head;
    }, 'Error');
  }
  // (Lists of the DOM read as lists.)
  const LISTS = /^(NodeList|HTMLCollection|Arguments|DOMTokenList|NamedNodeMap|FileList|DOMRectList|StyleSheetList|CSSRuleList|RadioNodeList|HTMLOptionsCollection|HTMLFormControlsCollection)$/;
  // A value with what is in it, as far as a line goes.
  function described(v, k) {
    if (k === 'Date') return attempt(() => Date.prototype.toString.call(v), 'Invalid Date');
    if (k === 'RegExp') return attempt(() => RegExp.prototype.toString.call(v), '/(?:)/');
    if (Array.isArray(v) || (ArrayBuffer.isView(v) && k !== 'DataView')) {
      const n = v.length, parts = [];
      for (let i = 0; i < n && i < 8; i++) parts.push(has.call(v, i) || !Array.isArray(v) ? brief(attempt(() => v[i], undefined)) : 'empty');
      if (n > 8) parts.push('…');
      return (Array.isArray(v) ? '' : k) + '(' + n + ') [' + parts.join(', ') + ']';
    }
    if (k === 'Map' || k === 'Set') {
      const parts = [];
      let n = 0;
      if (k === 'Map') Map.prototype.forEach.call(v, (val, key) => { if (n++ < 5) parts.push(brief(key) + ' => ' + brief(val)); });
      else Set.prototype.forEach.call(v, val => { if (n++ < 5) parts.push(brief(val)); });
      if (n > 5) parts.push('…');
      return k + '(' + n + ') {' + parts.join(', ') + '}';
    }
    if (k === 'Number' || k === 'String' || k === 'Boolean') return k + ' {' + brief(v.valueOf()) + '}';
    if (LISTS.test(k) && typeof v.length === 'number') {
      const n = v.length, parts = [];
      for (let i = 0; i < n && i < 8; i++) parts.push(brief(attempt(() => v[i], undefined)));
      if (n > 8) parts.push('…');
      return k + '(' + n + ') [' + parts.join(', ') + ']';
    }
    const c = className(v);
    const keys = Object.keys(v), parts = [];
    for (let i = 0; i < keys.length && i < 5; i++) {
      const d = Object.getOwnPropertyDescriptor(v, keys[i]);
      parts.push(keys[i] + ': ' + (d && 'value' in d ? brief(d.value) : '(…)'));
    }
    if (keys.length > 5) parts.push('…');
    return (c === 'Object' ? '' : c + ' ') + '{' + parts.join(', ') + '}';
  }
  // A value for the tools: {t: its kind, s: its text, id: the number to open it by,
  // nid: the node's number in the element tree, n: how long}.
  const MAX_TEXT = 4000;
  function desc(v, receiver) {
    const t = typeof v;
    if (v === undefined) return {t: 'undefined', s: 'undefined'};
    if (v === null) return {t: 'null', s: 'null'};
    if (t === 'boolean') return {t: t, s: String(v)};
    if (t === 'number') return {t: t, s: Object.is(v, -0) ? '-0' : String(v)};
    if (t === 'bigint') return {t: t, s: String(v) + 'n'};
    if (t === 'string') return {t: t, s: clip(v, MAX_TEXT), n: v.length};
    if (t === 'symbol') return {t: t, s: attempt(() => Symbol.prototype.toString.call(v), 'Symbol()')};
    const id = arguments.length > 1 ? hold(v, receiver) : hold(v);
    if (t === 'function') return {t: t, s: fnText(v), id: id};
    try {
      if (isNode(v)) return {t: 'node', s: nodeLabel(v), id: id, nid: nodeId(v)};
      const k = tag(v);
      if (k === 'Error' || k === 'DOMException') return {t: 'error', s: errorText(v), id: id};
      return {t: Array.isArray(v) ? 'array' : 'object', s: clip(described(v, k), MAX_TEXT), id: id};
    } catch (e) {
      return {t: 'object', s: 'Object', id: id};
    }
  }
  // Getters of a node that are not asked until someone wants them: they write out
  // a whole tree.
  const SLOW = {innerHTML: 1, outerHTML: 1, innerText: 1, outerText: 1, textContent: 1};
  // What is in a kept value: {rows: [{k: name, v: value, g: a getter not called yet,
  // d: not enumerable, x: not a property (an entry, the prototype), y: a symbol}],
  // more: how many were left out}.
  function props(id) {
    const o = objs.get(id);
    if (!o) return null;
    const v = o.v, r = o.r, rows = [];
    let more = 0;
    const k = tag(v);
    try {
      if (k === 'Map') {
        let n = 0;
        Map.prototype.forEach.call(v, (val, key) => { if (n++ < 500) rows.push({k: brief(key) + ' =>', v: desc(val), x: 1}); });
        more += Math.max(0, n - 500);
      } else if (k === 'Set') {
        let n = 0;
        Set.prototype.forEach.call(v, val => { if (n < 500) rows.push({k: String(n), v: desc(val), x: 1}); n++; });
        more += Math.max(0, n - 500);
      }
    } catch (e) {}
    const seen = new Set();
    const names = attempt(() => Object.getOwnPropertyNames(v), []);
    const symbols = attempt(() => Object.getOwnPropertySymbols(v), []);
    const LIMIT = 1000;
    const own = (key, sym) => {
      const d = attempt(() => Object.getOwnPropertyDescriptor(v, key), null);
      if (!d) return;
      const row = {k: sym ? attempt(() => Symbol.prototype.toString.call(key), 'Symbol()') : key};
      if (sym) row.y = 1;
      if (!d.enumerable) row.d = 1;
      if ('value' in d) row.v = desc(d.value);
      else if (d.get) row.g = 1;
      else row.v = desc(undefined);
      rows.push(row);
    };
    for (let i = 0; i < names.length; i++) {
      if (i >= LIMIT) { more += names.length - LIMIT; break; }
      seen.add(names[i]);
      own(names[i], false);
    }
    for (const s of symbols) own(s, true);
    // A node's properties are getters up its prototypes: shown with the node, as
    // they are what one opens a node for.
    if (v === r && isNode(v)) {
      const got = [];
      // (Up to, and without, the prototype of all objects: the page's, not this world's.)
      const up = o => attempt(() => Object.getPrototypeOf(o), null);
      for (let p = up(v); p && up(p); p = up(p)) {
        for (const name of attempt(() => Object.getOwnPropertyNames(p), [])) {
          if (seen.has(name)) continue;
          const d = attempt(() => Object.getOwnPropertyDescriptor(p, name), null);
          if (!d || !d.get) continue;
          seen.add(name);
          if (SLOW[name]) { got.push({k: name, g: 1, p: hold(p, r)}); continue; }
          try { got.push({k: name, v: desc(d.get.call(r))}); } catch (e) {}
        }
      }
      got.sort((a, b) => a.k < b.k ? -1 : a.k > b.k ? 1 : 0);
      for (const row of got) rows.push(row);
    }
    const proto = attempt(() => Object.getPrototypeOf(v), null);
    if (proto) {
      const d = attempt(() => Object.getOwnPropertyDescriptor(proto, 'constructor'), null);
      const name = d && d.value && typeof d.value.name === 'string' && d.value.name ? d.value.name : 'Object';
      rows.push({k: '[[Prototype]]', x: 1, d: 1, v: {t: 'object', s: name, id: hold(proto, r)}});
    }
    return {rows: rows, more: more};
  }
  // Calls a getter that was listed and not called.
  function getter(id, key, symbol) {
    const o = objs.get(id);
    if (!o) return null;
    try {
      let k = key;
      if (symbol) k = Object.getOwnPropertySymbols(o.v).find(s => Symbol.prototype.toString.call(s) === key);
      const d = Object.getOwnPropertyDescriptor(o.v, k);
      return desc(d.get.call(o.r));
    } catch (e) {
      return {t: 'error', s: attempt(() => String(e), 'Error')};
    }
  }
  // The console's evaluations end here (KwebView.runFormatted): the page's own world
  // ran the code, this describes what came of it.
  function format(value, error) {
    try {
      if (error) {
        return JSON.stringify({err: {message: String(error.message || 'Error'), stack: String(error.stack || ''),
                                     file: String(error.file || ''), line: error.line | 0, column: error.column | 0}});
      }
      const d = desc(value);
      // A promise says later what became of it.
      if (d.id && tag(value) === 'Promise') {
        d.promise = d.id;
        d.s = 'Promise {<pending>}';
        attempt(() => Promise.prototype.then.call(value,
          v => say({ev: 'settled', id: d.id, how: 'fulfilled', v: desc(v)}),
          e => say({ev: 'settled', id: d.id, how: 'rejected', v: desc(e)})));
      }
      return JSON.stringify({ok: d});
    } catch (e) {
      return JSON.stringify({err: {message: 'The value could not be shown: ' + attempt(() => String(e), '')}});
    }
  }

  // ---- nodes: the element tree ----
  // Each node the tools have seen has a number. (Weakly: a node that left the page
  // and that nothing else holds can go.)
  const nodeIds = new WeakMap(), nodeRefs = new Map();
  const weak = typeof WeakRef === 'function';
  let nextNode = 1;
  function nodeId(n) {
    let id = nodeIds.get(n);
    if (!id) {
      id = nextNode++;
      nodeIds.set(n, id);
      nodeRefs.set(id, weak ? new WeakRef(n) : n);
    }
    return id;
  }
  function nodeOf(id) {
    const r = nodeRefs.get(id);
    return r ? (weak ? r.deref() || null : r) : null;
  }
  // What the tree shows under a node: a shadow root, a frame's document and a
  // template's content first, then the children but for text that is only space.
  function kidsOf(n) {
    const out = [];
    if (n.nodeType === 1) {
      const sr = attempt(() => n.shadowRoot, null);
      if (sr) out.push(sr);
      const name = n.localName;
      if (name === 'iframe' || name === 'frame' || name === 'object' || name === 'embed') {
        const d = attempt(() => n.contentDocument, null);
        if (d) out.push(d);
      } else if (name === 'template') {
        const c = attempt(() => n.content, null);
        if (c) out.push(c);
      }
    }
    for (let c = n.firstChild; c; c = c.nextSibling) if (c.nodeType !== 3 || /\S/.test(c.nodeValue)) out.push(c);
    return out;
  }
  const oneLine = s => s.replace(/\s+/g, ' ').trim();
  function attrsOf(el, limit) {
    const out = [], a = el.attributes;
    for (let i = 0; a && i < a.length; i++) out.push([a[i].name, clip(a[i].value, limit)]);
    return out;
  }
  // An address as the tree shows it, with what was cut off its end there (`attrsOf`).
  function whole(n, shown) {
    if (!n || !n.attributes || !shown.endsWith('…')) return shown;
    const start = shown.slice(0, -1);
    for (let k = 0; k < n.attributes.length; k++) {
      const a = n.attributes[k], i = a.value.indexOf(start);
      if (i < 0) continue;
      const rest = a.value.slice(i);
      // (One among others there ends where they do.)
      if (/srcset$/i.test(a.name)) return rest.split(/\s/)[0].replace(/,+$/, '');
      return a.name === 'style' ? rest.split(/["')]/)[0] : rest;
    }
    return shown;
  }
  // A row of the tree: {id, t: the node's type, n: its name, a: attributes, v: text,
  // c: how many rows are under it, inl: its text when that is all it holds}.
  function describe(n) {
    const t = n.nodeType, d = {id: nodeId(n), t: t};
    if (t === 1) {
      d.n = n.localName;
      d.a = attrsOf(n, 200);
      const kids = kidsOf(n);
      if (kids.length === 1 && kids[0].nodeType === 3 && kids[0].nodeValue.length <= 200) d.inl = oneLine(kids[0].nodeValue);
      else d.c = kids.length;
    } else if (t === 3 || t === 8) {
      d.v = clip(oneLine(n.nodeValue), 600);
    } else if (t === 9) {
      d.n = '#document';
      d.v = attempt(() => n.URL, '');
      d.c = kidsOf(n).length;
    } else if (t === 10) {
      d.v = '<!DOCTYPE ' + n.name + '>';
    } else if (t === 11) {
      d.n = n.host ? '#shadow-root (' + attempt(() => n.mode, 'open') + ')' : '#document-fragment';
      d.c = kidsOf(n).length;
    } else {
      d.n = n.nodeName;
    }
    return d;
  }
  function root() {
    return {token: token, root: describe(doc)};
  }
  function children(id) {
    const n = nodeOf(id);
    if (!n) return null;
    const kids = kidsOf(n);
    // (Changes inside a shadow tree or a frame's document are not seen from the
    // document: they are watched once they are shown.)
    for (const k of kids) if (k.nodeType === 11 || k.nodeType === 9) watch(k);
    return kids.map(describe);
  }
  // What a node is in: its parent, the host of its shadow tree, the frame of its document.
  function above(n) {
    if (n.parentNode) return n.parentNode;
    if (n.nodeType === 11 && n.host) return n.host;
    if (n.nodeType === 9) return attempt(() => n.defaultView && n.defaultView.frameElement, null);
    return null;
  }
  // The way from the document down to a node, as numbers: to open the tree along it.
  function pathTo(id) {
    const out = [];
    for (let n = nodeOf(id); n; n = above(n)) out.unshift(nodeId(n));
    return out.length && nodeOf(out[0]) === doc ? out : null;
  }
  // The element at a place of the page (CSS pixels of the window), into shadow trees
  // and the frames that can be looked into.
  function nodeAt(x, y) {
    let d = doc, el = attempt(() => d.elementFromPoint(x, y), null);
    for (let i = 0; el && i < 50; i++) {
      const sr = attempt(() => el.shadowRoot, null);
      const inner = sr && attempt(() => sr.elementFromPoint(x, y), null);
      if (inner && inner !== el && inner.getRootNode() === sr) { el = inner; continue; }
      const fd = (el.localName === 'iframe' || el.localName === 'frame') && attempt(() => el.contentDocument, null);
      if (fd) {
        const at = inside(el);
        const within = attempt(() => fd.elementFromPoint(x - at[0], y - at[1]), null);
        if (within) { x -= at[0]; y -= at[1]; d = fd; el = within; continue; }
      }
      break;
    }
    return el ? nodeId(el) : 0;
  }
  // "Inspect Element" of the page's menu: the element at the click is noted at once
  // (WebTab.inspectElement), before the tools open and make the page narrower, and
  // asked for by the tools when they are there.
  let markedNode = 0;
  function mark(x, y) { markedNode = nodeAt(x, y); return markedNode; }
  function marked() { const id = markedNode; markedNode = 0; return id; }
  // The box of the element at a place of the page's window (the measuring tool's
  // "between elements"), with the node's number and name.
  function boxAt(x, y) {
    const id = nodeAt(x, y);
    const n = id ? nodeOf(id) : null;
    const b = n ? boxOf(n) : null;
    if (b) b.id = id;
    return b;
  }
  // Where a frame's document begins, in its parent's window.
  function inside(frame) {
    const r = frame.getBoundingClientRect();
    const cs = attempt(() => frame.ownerDocument.defaultView.getComputedStyle(frame), null);
    const px = p => cs ? parseFloat(cs.getPropertyValue(p)) || 0 : 0;
    return [r.left + frame.clientLeft + px('padding-left'), r.top + frame.clientTop + px('padding-top')];
  }
  // Where a document's window begins in the page's.
  function offsetOf(d) {
    let x = 0, y = 0;
    for (let i = 0; d && d !== doc && i < 20; i++) {
      const f = attempt(() => d.defaultView.frameElement, null);
      if (!f) break;
      const at = inside(f);
      x += at[0]; y += at[1];
      d = f.ownerDocument;
    }
    return [x, y];
  }
  const sides = (cs, before, after) => ['top', 'right', 'bottom', 'left'].map(s => parseFloat(cs.getPropertyValue(before + s + after)) || 0);
  // A node's box in the page's window (CSS pixels), with its margins, borders and
  // padding: for the tools to draw over the page, and for the box model.
  function boxOf(n) {
    return attempt(() => {
      let el = n;
      if (n.nodeType === 9) el = n.documentElement;
      else if (n.nodeType === 11) el = n.host || null;
      if (!el) return null;
      let r;
      if (el.nodeType === 1) r = el.getBoundingClientRect();
      else if (el.nodeType === 3) {
        const range = el.ownerDocument.createRange();
        range.selectNodeContents(el);
        r = range.getBoundingClientRect();
      } else return null;
      const at = offsetOf(el.ownerDocument);
      const b = {x: r.left + at[0], y: r.top + at[1], w: r.width, h: r.height, name: nodeName(el)};
      if (el.nodeType === 1) {
        const cs = el.ownerDocument.defaultView.getComputedStyle(el);
        b.m = sides(cs, 'margin-', '');
        b.b = sides(cs, 'border-', '-width');
        b.p = sides(cs, 'padding-', '');
      }
      return b;
    }, null);
  }

  // ---- styles ----
  // Splits at a separator that is not inside brackets or quotes.
  function splitTop(s, sep) {
    const out = [];
    let depth = 0, quote = '', cur = '';
    for (let i = 0; i < s.length; i++) {
      const c = s[i];
      if (c === '\\') { cur += c + (s[++i] || ''); continue; }
      if (quote) { cur += c; if (c === quote) quote = ''; continue; }
      if (c === '"' || c === "'") { quote = c; cur += c; continue; }
      if (c === '(' || c === '[') depth++;
      else if (c === ')' || c === ']') depth--;
      if (c === sep && depth <= 0) { out.push(cur); cur = ''; } else cur += c;
    }
    out.push(cur);
    return out.map(x => x.trim()).filter(x => x !== '');
  }
  // How specific a selector is, near enough to order rules by (the lists inside
  // :is() and :not() are counted as written, :where() as nothing).
  function specificity(sel) {
    let a = 0, b = 0, c = 0;
    let s = sel.replace(/\\./g, 'x').replace(/"[^"]*"|'[^']*'/g, '');
    s = s.replace(/:where\((?:[^()]|\([^()]*\))*\)/g, ' ');
    s = s.replace(/:(?:is|not|has|matches)\(/g, ' (');
    s = s.replace(/\[[^\]]*\]/g, () => { b++; return ' '; });
    s = s.replace(/#[^\s.#:\[\]()>+~,*]+/g, () => { a++; return ' '; });
    s = s.replace(/\.[^\s.#:\[\]()>+~,*]+/g, () => { b++; return ' '; });
    s = s.replace(/::[\w-]+(?:\([^)]*\))?/g, () => { c++; return ' '; });
    s = s.replace(/:[\w-]+(?:\([^)]*\))?/g, () => { b++; return ' '; });
    s = s.replace(/[^\s()>+~,*]+/g, () => { c++; return ' '; });
    return a * 1000000 + b * 1000 + c;
  }
  function declsOf(style) {
    const out = [];
    if (!style) return out;
    const text = attempt(() => style.cssText, '') || '';
    for (const part of splitTop(text, ';')) {
      const i = part.indexOf(':');
      if (i < 1) continue;
      let value = part.slice(i + 1).trim(), important = false;
      const m = value.match(/\s*!\s*important\s*$/i);
      if (m) { important = true; value = value.slice(0, m.index); }
      out.push({n: part.slice(0, i).trim(), v: value, i: important});
    }
    if (!out.length) {
      for (let i = 0; i < style.length; i++) {
        const name = style[i] || style.item(i);
        out.push({n: name, v: style.getPropertyValue(name), i: style.getPropertyPriority(name) === 'important'});
      }
    }
    return out;
  }
  // The style rules of the latest element asked about, by number: to change them.
  let rules = new Map(), nextRule = 1;
  // The rules of the page's style sheets that apply to an element, the strongest
  // first. Not among them: the browser's own style sheet, rules for ::before and the
  // like, and the sheets of other sites that may not be read (their addresses are
  // given as `blocked`). Whether a @container or a @scope applies isn't looked into: it is
  // said of the rules in one.
  function matched(el) {
    const d = el.ownerDocument, view = d.defaultView, found = [], blocked = [];
    let order = 0;
    const media = text => !text || attempt(() => view.matchMedia(text).matches, true);
    // The layers, in the order they are first named; what stands in none is the last.
    const outside = {kids: new Map()};
    const layerIn = (layer, name) => {
      if (!name) { const own = {kids: new Map()}; layer.kids.set(own, own); return own; }
      for (const part of name.trim().split('.')) {
        if (!layer.kids.has(part)) layer.kids.set(part, {kids: new Map()});
        layer = layer.kids.get(part);
      }
      return layer;
    };
    const match = (r, selector, style, sheet, at, layer) => {
      let best = null;
      for (const part of splitTop(selector, ',')) {
        if (!attempt(() => el.matches(part), false)) continue;
        const sp = specificity(part);
        if (!best || sp > best.sp) best = {part: part, sp: sp};
      }
      if (best) found.push({r: r, sel: selector, style: style, hit: best.part, sp: best.sp, order: order, sheet: sheet, within: at, layer: layer});
    };
    // A rule within a style rule: `&` is what that one selects, and without one it is
    // something below that.
    const nested = (selector, parent) => parent === null ? selector
      : splitTop(selector, ',').map(part => part.includes('&') ? part.replace(/&/g, ':is(' + parent + ')') : ':is(' + parent + ') ' + part).join(', ');
    const walk = (list, sheet, within, layer, parent) => {
      for (let i = 0; i < list.length; i++) {
        const r = list[i];
        order++;
        if (typeof r.selectorText === 'string' && r.style) {
          const selector = nested(r.selectorText, parent);
          match(r, selector, r.style, sheet, within, layer);
          const inner = attempt(() => r.cssRules, null);
          if (inner && inner.length) walk(inner, sheet, within, layer, selector);
        } else if (r.style && parent !== null && !r.cssRules) {
          // (Declarations of a style rule's that stand after a rule in it, or in a @media.)
          match(r, parent, r.style, sheet, within, layer);
        } else if (r.styleSheet) {
          // @import
          const inner = attempt(() => r.styleSheet.cssRules, null);
          const name = attempt(() => r.layerName, null);
          if (inner && media(attempt(() => r.media.mediaText, ''))) walk(inner, r.styleSheet, within, typeof name === 'string' ? layerIn(layer, name) : layer, null);
        } else if (attempt(() => /^@layer\b[^{]*;?$/.test(r.cssText), false)) {
          for (const name of splitTop(r.cssText.replace(/^@layer|;$/g, ''), ',')) layerIn(layer, name);
        } else if (r.cssRules) {
          const cond = attempt(() => r.conditionText, undefined);
          const name = attempt(() => r.cssText.match(/^@[\w-]+/)[0], '@');
          if (r.media) {
            if (media(r.media.mediaText)) walk(r.cssRules, sheet, within.concat(['@media ' + r.media.mediaText]), layer, parent);
          } else if (name === '@supports') {
            if (attempt(() => view.CSS.supports(cond), true)) walk(r.cssRules, sheet, within.concat(['@supports ' + cond]), layer, parent);
          } else if (name === '@layer' || name === '@container' || name === '@scope') {
            const head = attempt(() => r.cssText.split('{')[0].trim(), name);
            walk(r.cssRules, sheet, within.concat([name === '@layer' ? head : head + ' (not checked)']),
                 name === '@layer' ? layerIn(layer, head.slice(name.length)) : layer, parent);
          }
        }
      }
    };
    const scope = attempt(() => el.getRootNode(), d);
    const lists = [];
    const from = scope && scope.nodeType === 11 && scope.host ? scope : d;
    for (const s of attempt(() => Array.from(from.styleSheets), [])) lists.push(s);
    for (const s of attempt(() => Array.from(from.adoptedStyleSheets || []), [])) lists.push(s);
    for (const sheet of lists) {
      if (sheet.disabled || !media(attempt(() => sheet.media.mediaText, ''))) continue;
      let list = null;
      try { list = sheet.cssRules; } catch (e) { blocked.push(sheet.href || '(a style sheet)'); continue; }
      if (list) walk(list, sheet, [], outside, null);
    }
    // (A layer's own rules win over those of the layers in it.)
    let level = 0;
    const count = layer => { for (const kid of layer.kids.values()) count(kid); layer.level = level++; };
    count(outside);
    found.sort((x, y) => y.layer.level - x.layer.level || y.sp - x.sp || y.order - x.order);
    rules = new Map();
    return {
      blocked: blocked,
      rules: found.map(f => {
        const id = nextRule++;
        rules.set(id, f.r);
        const href = attempt(() => f.sheet.href, '') || '';
        return {rid: id, sel: clip(f.sel, 400), hit: f.hit, within: f.within, layer: f.layer.level, href: href,
                src: href ? href.split(/[?#]/)[0].split('/').pop() || href : attempt(() => f.sheet.ownerNode ? '<style>' : 'made by script', '<style>'),
                decls: declsOf(f.style)};
      }),
    };
  }
  // All there is to say of a node for the side of the tree: where it is, its
  // attributes, its box, the element's own style and the rules that apply. A
  // declaration that loses to a stronger one of the same property is marked `o`.
  function detail(id) {
    const n = nodeOf(id);
    if (!n) return null;
    const out = {id: id, t: n.nodeType, path: []};
    for (let p = n; p && p !== doc; p = above(p)) out.path.unshift({id: nodeId(p), s: nodeName(p)});
    if (n.nodeType !== 1) return out;
    out.attrs = attrsOf(n, 20000);
    out.box = boxOf(n);
    const view = n.ownerDocument.defaultView;
    const cs = attempt(() => view.getComputedStyle(n), null);
    if (cs) {
      out.lay = {};
      for (const p of ['display', 'position', 'box-sizing', 'float', 'z-index', 'overflow']) out.lay[p] = attempt(() => cs.getPropertyValue(p), '');
    }
    out.inline = declsOf(attempt(() => n.style, null));
    const m = attempt(() => matched(n), {rules: [], blocked: []});
    out.rules = m.rules;
    out.blocked = m.blocked;
    // (Of two that are !important the one in the earlier layer wins, and the element's own
    // style over both.)
    const winner = new Map();
    for (const part of [{layer: -1, decls: out.inline}].concat(out.rules)) for (const d of part.decls) {
      const w = winner.get(d.n);
      if (!w || (d.i && (!w.d.i || part.layer < w.layer))) winner.set(d.n, {d: d, layer: part.layer});
    }
    for (const part of [{decls: out.inline}].concat(out.rules)) for (const d of part.decls) if (winner.get(d.n).d !== d) d.o = 1;
    return out;
  }
  function computed(id) {
    const n = nodeOf(id);
    if (!n || n.nodeType !== 1) return null;
    const cs = n.ownerDocument.defaultView.getComputedStyle(n), out = [];
    for (let i = 0; i < cs.length; i++) {
      const name = cs[i] || cs.item(i);
      out.push([name, cs.getPropertyValue(name)]);
    }
    out.sort((a, b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0);
    return out;
  }
  // Sets a property in a style; false for a value the engine doesn't take, which leaves
  // things as they were: without the property, or with the value it had.
  function setIn(style, name, value, important) {
    const said = () => style.getPropertyValue(name) + '!' + style.getPropertyPriority(name);
    const before = said();
    style.setProperty(name, value, important ? 'important' : '');
    if (style.getPropertyValue(name) === '') return false;
    return said() !== before || attempt(() => win.CSS.supports(name, value), true);
  }
  // Changes a declaration: of the rule with this number, or (0) of the element's own
  // style. Without a value it is taken out.
  function setDecl(rid, id, name, value, important) {
    const target = rid ? rules.get(rid) : nodeOf(id);
    if (!target || !target.style) return {ok: false, why: 'The rule is no longer there.'};
    try {
      if (value === null || value === '') target.style.removeProperty(name);
      else if (!setIn(target.style, name, value, important)) return {ok: false, why: 'Not a value ' + name + ' takes.'};
      return {ok: true};
    } catch (e) {
      return {ok: false, why: String(e)};
    }
  }

  // A property of the element set from the computed style or the box (any of them, the
  // computed ones too): on the element's own style, where it beats the rules that are no
  // stronger; where a stronger rule (!important) still wins, set again as !important.
  // Says whether the property took the value, and what it computes to now.
  function setComputed(id, name, value) {
    const n = nodeOf(id);
    if (!n || n.nodeType !== 1 || !n.style) return {ok: false, why: 'The element is no longer there.'};
    const view = n.ownerDocument.defaultView;
    try {
      const before = view.getComputedStyle(n).getPropertyValue(name);
      if (!setIn(n.style, name, value, false)) return {ok: false, why: 'Not a value ' + name + ' takes.'};
      let now = view.getComputedStyle(n).getPropertyValue(name);
      let forced = false;
      if (now === before && value.trim() !== before) {
        n.style.setProperty(name, value, 'important');
        now = view.getComputedStyle(n).getPropertyValue(name);
        forced = true;
      }
      return {ok: true, now, forced, still: now === before && value.trim() !== before};
    } catch (e) {
      return {ok: false, why: String(e)};
    }
  }

  // ---- changing nodes ----
  function done(f) {
    try { f(); return {ok: true}; } catch (e) { return {ok: false, why: attempt(() => String(e), 'It failed.')}; }
  }
  function setAttr(id, name, value) {
    const n = nodeOf(id);
    return n ? done(() => value === null ? n.removeAttribute(name) : n.setAttribute(name, value)) : null;
  }
  // An attribute as one would write it, for reading and editing: between the quotation marks
  // that are not in its value, and with nothing escaped that is read as it stands. (outerHTML has
  // every value between "", with each " in it as &quot;: the JSON in a data attribute could not
  // be read, let alone changed.) The tree shows it alike (KwebDevElements.qml, `quoted`).
  function attrText(name, value) {
    if (value === '') return name;
    const q = value.includes('"') && !value.includes("'") ? "'" : '"';
    let s = value;
    // An & only where it would be taken for a character ("&copy;", not "?a=1&b=2" or "a & b"):
    // an inert document says so.
    if (/&[#a-z]/i.test(value)) {
      const probe = '<a x="' + value.replace(/"/g, '&quot;') + '"></a>';
      const read = attempt(() => new DOMParser().parseFromString(probe, 'text/html').body.firstChild.getAttribute('x'), null);
      if (read !== value) s = s.replace(/&(?=[#a-z])/gi, '&amp;');
    }
    if (q === '"') s = s.replace(/"/g, '&quot;');
    return name + '=' + q + s + q;
  }
  // An element's markup for editing: as outerHTML, but for the attributes.
  const RAW_TEXT = new Set(['style', 'script', 'xmp', 'iframe', 'noembed', 'noframes', 'plaintext', 'noscript']);
  function markupOf(root) {
    const HTML = 'http://www.w3.org/1999/xhtml', out = [];
    const write = n => {
      const t = n.nodeType;
      if (t === 3 || t === 4) {
        const p = n.parentNode, raw = p && p.nodeType === 1 && p.namespaceURI === HTML && RAW_TEXT.has(p.localName);
        const v = n.nodeValue || '';
        out.push(raw ? v : escText(v).replace(/\u00a0/g, '&nbsp;'));
      } else if (t === 8) out.push('<!--' + n.nodeValue + '-->');
      else if (t === 7) out.push('<?' + n.target + ' ' + n.nodeValue + '>');
      else if (t === 1) {
        const html = n.namespaceURI === HTML, name = html ? n.localName : n.nodeName;
        out.push('<' + name);
        for (const a of Array.from(n.attributes)) out.push(' ' + attrText(a.name, a.value));
        out.push('>');
        if (html && VOID.has(name)) return;
        for (const kid of Array.from((html && name === 'template' && n.content || n).childNodes)) write(kid);
        out.push('</' + name + '>');
      }
    };
    write(root);
    return out.join('');
  }
  // The opening tag as written out, for editing ({text, at: where each attribute begins in
  // it}), and what was made of it put back: the attributes become those of the text. (The
  // element's name stays.)
  function tagText(id) {
    const n = nodeOf(id);
    if (!n) return null;
    if (n.nodeType !== 1) return {text: n.nodeValue || ''};
    let s = '<' + n.localName;
    const at = [];
    for (const a of Array.from(n.attributes)) { at.push(s.length + 1); s += ' ' + attrText(a.name, a.value); }
    return {text: s + '>', at: at};
  }
  function setTag(id, text) {
    const n = nodeOf(id);
    if (!n) return null;
    if (n.nodeType !== 1) return done(() => { n.nodeValue = text; });
    return done(() => {
      const m = text.trim().match(/^<?\s*([^\s>\/]*)([\s\S]*?)\/?>?$/);
      if (m && m[1].toLowerCase() !== n.localName.toLowerCase()) throw new Error('What an element is can\'t be changed here: use “Edit as HTML”.');
      // (Read by an inert document: nothing in the text runs or loads. In a drawing where the
      // element is of one: a parser of HTML makes every name small, and there `viewBox` is
      // spelled so.)
      const own = n.namespaceURI === 'http://www.w3.org/1999/xhtml' ? null : new Map(Array.from(n.attributes).map(a => [a.name.toLowerCase(), a.name]));
      const body = new DOMParser().parseFromString((own ? '<svg><g ' : '<div ') + (m ? m[2] : '') + (own ? '></g></svg>' : '></div>'), 'text/html').body;
      const parsed = own ? body.firstChild && body.firstChild.firstChild : body.firstChild;
      if (!parsed || !parsed.attributes) throw new Error('The attributes could not be read.');
      const want = new Map(Array.from(parsed.attributes).map(a => [own && own.get(a.name.toLowerCase()) || a.name, a]));
      for (const a of Array.from(n.attributes)) if (!want.has(a.name)) n.removeAttribute(a.name);
      for (const [name, a] of want) {
        if (n.getAttribute(name) === a.value) continue;
        if (a.namespaceURI) n.setAttributeNS(a.namespaceURI, name, a.value);
        else n.setAttribute(name, a.value);
      }
    });
  }
  // The text an element shows on its own row (it holds nothing else), or a text
  // node's or a comment's own.
  function onlyText(n) {
    if (n.nodeType !== 1) return n;
    const kids = kidsOf(n);
    return kids.length === 1 && kids[0].nodeType === 3 ? kids[0] : null;
  }
  function textOf(id) {
    const n = nodeOf(id), t = n && onlyText(n);
    return t ? {text: t.nodeValue || ''} : n && n.nodeType === 1 && !kidsOf(n).length ? {text: ''} : null;
  }
  function setTextOf(id, value) {
    const n = nodeOf(id);
    if (!n) return null;
    const t = onlyText(n);
    if (t) return done(() => { t.nodeValue = value; });
    return kidsOf(n).length ? {ok: false, why: 'The element holds more than text.'} : done(() => { n.textContent = value; });
  }
  function outer(id) {
    const n = nodeOf(id);
    if (!n) return null;
    return {text: attempt(() => n.nodeType === 1 ? n.outerHTML : n.nodeType === 9 ? new XMLSerializer().serializeToString(n) : n.nodeValue || '', '')};
  }
  // The same to edit (`outer` is what the page's outerHTML says: for a copy).
  function markup(id) {
    const n = nodeOf(id);
    return n && n.nodeType === 1 ? {text: markupOf(n)} : outer(id);
  }
  function setOuter(id, html) {
    const n = nodeOf(id);
    return n && n.nodeType === 1 ? done(() => { n.outerHTML = html; }) : null;
  }
  function remove(id) {
    const n = nodeOf(id);
    return n && n.parentNode ? done(() => n.parentNode.removeChild(n)) : null;
  }
  function scrollTo(id) {
    let n = nodeOf(id);
    if (n && n.nodeType !== 1) n = n.parentElement;
    return n ? done(() => n.scrollIntoView({block: 'center', inline: 'nearest'})) : null;
  }
  // A selector that finds the element: its id where it has one of its own, else
  // the way down from the nearest thing that has.
  function selector(id) {
    let n = nodeOf(id);
    if (!n || n.nodeType !== 1) return null;
    const esc = s => attempt(() => win.CSS.escape(s), s);
    const parts = [];
    for (; n && n.nodeType === 1; n = n.parentElement) {
      if (n.id && attempt(() => n.getRootNode().querySelectorAll('#' + esc(n.id)).length === 1, false)) { parts.unshift('#' + esc(n.id)); break; }
      let part = n.localName;
      const p = n.parentElement;
      if (p) {
        const same = Array.from(p.children).filter(c => c.localName === n.localName);
        if (same.length > 1) part += ':nth-of-type(' + (same.indexOf(n) + 1) + ')';
      }
      parts.unshift(part);
    }
    return {text: parts.join(' > ')};
  }
  // Puts the node where the console's code can reach it: a name on the page's
  // window, which the page can see too. Only when asked for.
  let stored = 0;
  function store(id) {
    const n = nodeOf(id);
    if (!n) return null;
    let name;
    do { name = 'temp' + (++stored); } while (name in win);
    win[name] = n;
    return {name: name};
  }
  function nodeValueOf(id) {
    const n = nodeOf(id);
    return n ? desc(n) : null;
  }
  // The nodes a search finds, in the page's order: by selector, and by what their
  // names, attributes and text hold.
  function find(query) {
    const hits = new Set();
    const q = String(query).trim();
    if (!q) return [];
    attempt(() => doc.querySelectorAll(q).forEach(n => { if (hits.size < 300) hits.add(n); }));
    const lower = q.toLowerCase();
    attempt(() => {
      // (Elements, text and comments.)
      const walker = doc.createTreeWalker(doc, 1 | 4 | 128);
      for (let n = walker.nextNode(); n && hits.size < 300; n = walker.nextNode()) {
        if (n.nodeType === 1) {
          let found = n.localName.indexOf(lower) >= 0;
          for (let i = 0; !found && i < n.attributes.length; i++) found = (n.attributes[i].name + '="' + n.attributes[i].value + '"').toLowerCase().indexOf(lower) >= 0;
          if (found) hits.add(n);
        } else if (/\S/.test(n.nodeValue) && n.nodeValue.toLowerCase().indexOf(lower) >= 0) {
          hits.add(n);
        }
      }
    });
    const list = Array.from(hits);
    list.sort((a, b) => a === b ? 0 : (a.compareDocumentPosition(b) & 4 ? -1 : 1));
    return list.map(nodeId);
  }

  // ---- the element picker ----
  // While it is on, the pointer over the page says which element is under it and a
  // click chooses it; the page gets neither the click nor what leads up to it.
  let picking = false, hovered = null;
  const pickWindows = [];
  function windows(w, out) {
    out.push(w);
    const n = attempt(() => w.frames.length, 0);
    for (let i = 0; i < n; i++) {
      const f = attempt(() => w.frames[i], null);
      if (f && attempt(() => !!f.document, false)) windows(f, out);
    }
    return out;
  }
  const targetOf = e => {
    const path = attempt(() => e.composedPath(), null);
    let t = path && path.length ? path[0] : e.target;
    if (t && t.nodeType === 3) t = t.parentNode;
    return t && t.nodeType === 1 ? t : null;
  };
  const swallow = e => { e.preventDefault(); e.stopImmediatePropagation(); };
  const onMove = e => {
    const t = targetOf(e);
    if (!t || t === hovered) return;
    hovered = t;
    say({ev: 'hover', box: boxOf(t)});
  };
  const onScroll = () => { if (hovered) say({ev: 'hover', box: boxOf(hovered)}); };
  const onClick = e => {
    swallow(e);
    const t = targetOf(e);
    pick(false);
    say({ev: 'picked', id: t ? nodeId(t) : 0});
  };
  const onKey = e => {
    if (e.key !== 'Escape') return;
    swallow(e);
    pick(false);
    say({ev: 'picked', id: 0});
  };
  const SWALLOWED = ['mousedown', 'mouseup', 'pointerdown', 'pointerup', 'dblclick', 'auxclick', 'contextmenu'];
  function pick(on) {
    on = !!on;
    if (on === picking) return picking;
    picking = on;
    hovered = null;
    const list = on ? windows(win, []) : pickWindows.splice(0);
    for (const w of list) attempt(() => {
      const f = on ? w.addEventListener : w.removeEventListener;
      f.call(w, 'mousemove', onMove, true);
      f.call(w, 'click', onClick, true);
      f.call(w, 'keydown', onKey, true);
      f.call(w, 'scroll', onScroll, true);
      for (const type of SWALLOWED) f.call(w, type, swallow, true);
    });
    if (on) for (const w of list) pickWindows.push(w);
    return picking;
  }

  // ---- changes to the DOM, for the tree ----
  // Only of nodes the tools have seen (those have numbers), gathered for a moment and
  // said in one go: {kids: nodes whose children changed, rows: those nodes, and the
  // ones whose attributes or text changed, as the tree shows them now}.
  // While the tree isn't looked at (`quiet`) it is only noted which they are.
  let observer = null, pending = null, flushTimer = 0, quiet = false;
  const watched = [];
  const WATCH = {subtree: true, childList: true, attributes: true, characterData: true};
  function flush() {
    flushTimer = 0;
    const p = pending;
    pending = null;
    if (!p) return;
    const rows = [];
    for (const id of p.rows) {
      const n = nodeOf(id);
      if (n) rows.push(describe(n));
    }
    say({ev: 'dom', kids: Array.from(p.kids), rows: rows});
  }
  function noted(records) {
    for (const r of records) {
      const id = nodeIds.get(r.target);
      const parent = r.target.parentNode && nodeIds.get(r.target.parentNode);
      if (!id && !(r.type === 'characterData' && parent)) continue;
      if (!pending) pending = {kids: new Set(), rows: new Set()};
      if (r.type === 'childList') pending.kids.add(id);
      if (id) pending.rows.add(id);
      // (A text that changed can be what its element shows on its own row.)
      if (r.type === 'characterData' && parent) pending.rows.add(parent);
    }
    if (pending && !flushTimer && !quiet) flushTimer = win.setTimeout(flush, 150);
  }
  function watch(node) {
    if (!observer || watched.indexOf(node) >= 0) return;
    watched.push(node);
    attempt(() => observer.observe(node, WATCH));
  }
  function observe(on, unseen) {
    quiet = !!unseen;
    if (!on) {
      if (observer) observer.disconnect();
      observer = null;
      pending = null;
      watched.length = 0;
      return false;
    }
    if (!observer) {
      observer = new MutationObserver(noted);
      watch(doc);
    }
    if (pending && !flushTimer && !quiet) flushTimer = win.setTimeout(flush, 0);
    return true;
  }

  // ---- storage ----
  const areaOf = name => name === 'local' ? win.localStorage : win.sessionStorage;
  function entries(s) {
    const out = [];
    for (let i = 0; i < s.length; i++) {
      const k = s.key(i);
      out.push([k, s.getItem(k)]);
    }
    return out;
  }
  // What the page's scripts can see of what the site keeps: both storages and the
  // cookies that are not kept from scripts (HttpOnly ones are, here as for the page).
  function storage() {
    const out = {origin: attempt(() => win.location.origin, ''), errors: {}};
    for (const name of ['local', 'session']) {
      try { out[name] = entries(areaOf(name)); } catch (e) { out[name] = []; out.errors[name] = String(e); }
    }
    try {
      out.cookies = doc.cookie.split(/;\s*/).filter(c => c !== '').map(c => {
        const i = c.indexOf('=');
        return i < 0 ? ['', c] : [c.slice(0, i), c.slice(i + 1)];
      });
    } catch (e) { out.cookies = []; out.errors.cookies = String(e); }
    return out;
  }
  // What a cookie's name asks of it: without it the browser leaves the cookie as it was.
  const promised = name => /^__(host|secure)-/i.test(name) ? '; secure' : '';
  // A cookie is taken away by letting it run out, under each path and domain it can
  // have been set with: the page isn't told which it was.
  function dropCookie(name) {
    const host = win.location.hostname, path = win.location.pathname;
    const paths = ['/'], domains = ['', host];
    for (let i = path.indexOf('/', 1); i > 0; i = path.indexOf('/', i + 1)) { paths.push(path.slice(0, i)); paths.push(path.slice(0, i + 1)); }
    paths.push(path);
    const labels = host.split('.');
    for (let i = 0; i < labels.length - 1; i++) domains.push('.' + labels.slice(i).join('.'));
    for (const p of paths) for (const d of domains) doc.cookie = name + '=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=' + p + (d ? '; domain=' + d : '') + promised(name);
  }
  // A cookie is kept until `expires` (a date the page's Date reads), or for the session
  // without one.
  function storageSet(area, key, value, was, expires) {
    return done(() => {
      const renamed = typeof was === 'string' && was !== key;
      if (area === 'cookies') {
        let until = '';
        if (expires) {
          const when = new Date(expires);
          if (isNaN(when.getTime())) throw new Error('Not a date: ' + expires);
          until = '; expires=' + when.toUTCString();
        }
        if (renamed) dropCookie(was);
        doc.cookie = key + '=' + value + '; path=/' + until + promised(key);
      } else {
        if (renamed) areaOf(area).removeItem(was);
        areaOf(area).setItem(key, value);
      }
    });
  }
  function storageRemove(area, key) {
    return done(() => area === 'cookies' ? dropCookie(key) : areaOf(area).removeItem(key));
  }
  function storageClear(area) {
    return done(() => {
      if (area !== 'cookies') { areaOf(area).clear(); return; }
      for (const c of storage().cookies) dropCookie(c[0]);
    });
  }

  // ---- the network, as the page's own timings have it ----
  function perf() {
    const p = win.performance, out = {res: [], nav: null, now: attempt(() => p.now(), 0)};
    const entry = e => ({
      u: e.name, it: e.initiatorType || '', s: e.startTime, d: e.duration,
      ts: e.transferSize, es: e.encodedBodySize, ds: e.decodedBodySize,
      st: e.responseStatus || 0, proto: e.nextHopProtocol || '',
      dns: (e.domainLookupEnd - e.domainLookupStart) || 0,
      con: (e.connectEnd - e.connectStart) || 0,
      tls: e.secureConnectionStart ? (e.connectEnd - e.secureConnectionStart) || 0 : 0,
      req: e.requestStart || 0, rs: e.responseStart || 0, re: e.responseEnd || 0,
    });
    attempt(() => { for (const e of p.getEntriesByType('resource')) out.res.push(entry(e)); });
    attempt(() => {
      const n = p.getEntriesByType('navigation')[0];
      if (n) {
        out.nav = entry(n);
        out.nav.u = doc.URL;
        out.nav.dcl = n.domContentLoadedEventEnd || 0;
        out.nav.load = n.loadEventEnd || 0;
      }
    });
    return out;
  }

  // ---- performance (KwebDevPerformance.qml) ----
  // What the page holds: its script thread (its id, its JavaScript heap, how many
  // documents share it: __kwebPerformance, the engine's), the elements of its document,
  // its frames, and what it has loaded.
  function stats() {
    const out = {thread: 0, heap: 0, documents: 0};
    attempt(() => {
      if (typeof __kwebPerformance === 'function') Object.assign(out, JSON.parse(__kwebPerformance()));
    });
    out.nodes = attempt(() => doc.getElementsByTagName('*').length, 0);
    out.frames = attempt(() => win.frames.length, 0);
    attempt(() => {
      const list = win.performance.getEntriesByType('resource');
      let bytes = 0;
      for (const e of list) bytes += e.transferSize || 0;
      out.resources = list.length;
      out.transferred = bytes;
    });
    return out;
  }

  // ---- sources ----
  // Each script and style sheet has a number, as the nodes have (`i`): by its place in the
  // page it would be another's as soon as one is added.
  const sourceIds = new WeakMap(), sourceRefs = new Map();
  let nextSource = 1;
  function sourceId(o) {
    let id = sourceIds.get(o);
    if (!id) {
      id = nextSource++;
      sourceIds.set(o, id);
      sourceRefs.set(id, weak ? new WeakRef(o) : o);
    }
    return id;
  }
  // (Throws for one that is gone: "It is no longer there.")
  function sourceOf(id) {
    const r = sourceRefs.get(id), o = r && weak ? r.deref() : r;
    if (!o) throw new Error('gone');
    return o;
  }
  function sources() {
    const out = [{k: 'doc', i: 0, s: doc.URL}];
    attempt(() => {
      const scripts = doc.scripts;
      let inline = 0;
      for (let i = 0; i < scripts.length; i++) {
        const s = scripts[i];
        out.push({k: 'script', i: sourceId(s), s: s.src || 'script in the page #' + (++inline), inl: !s.src});
      }
    });
    attempt(() => {
      const sheets = doc.styleSheets;
      let inline = 0;
      for (let i = 0; i < sheets.length; i++) {
        const s = sheets[i];
        out.push({k: 'sheet', i: sourceId(s), s: s.href || 'style in the page #' + (++inline), inl: !s.href});
      }
    });
    return out;
  }
  // The text of one of them. The page's own is at hand; a file is fetched again, as
  // the page could (from the cache where it is there), and said when it has come:
  // {ev: "source", req, text or error}.
  const MAX_SOURCE = 1500000;
  // The page's markup laid out: an element a line, indented by depth; a short text in
  // the line of its element. What scripts, styles, <pre> and text areas hold stays as
  // it is.
  const VOID = new Set(['area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input', 'link', 'meta', 'source', 'track', 'wbr']);
  const RAW = new Set(['script', 'style', 'pre', 'textarea']);
  const escText = t => t.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  function openTag(n) {
    let s = '<' + n.localName;
    for (const a of Array.from(n.attributes)) s += ' ' + attrText(a.name, a.value);
    return s + '>';
  }
  function prettyMarkup(node, depth, out) {
    const ind = '  '.repeat(depth);
    for (const c of Array.from(node.childNodes)) {
      if (out.length > 200000) return;
      if (c.nodeType === 3) {
        const t = c.data.replace(/\s+/g, ' ').trim();
        if (t) out.push(ind + escText(t));
      } else if (c.nodeType === 8) {
        out.push(ind + '<!--' + c.data + '-->');
      } else if (c.nodeType === 1) {
        const name = c.localName, open = openTag(c), close = '</' + name + '>';
        if (VOID.has(name)) out.push(ind + open);
        else if (RAW.has(name)) out.push(ind + open + c.innerHTML + close);
        else if (c.childNodes.length === 0) out.push(ind + open + close);
        else if (c.childNodes.length === 1 && c.firstChild.nodeType === 3 && c.firstChild.data.trim().length < 80)
          out.push(ind + open + escText(c.firstChild.data.replace(/\s+/g, ' ').trim()) + close);
        else {
          out.push(ind + open);
          prettyMarkup(c, depth + 1, out);
          out.push(ind + close);
        }
      }
    }
  }
  function sourceText(kind, i, req, pretty) {
    return attempt(() => {
      if (kind === 'doc') {
        const dt = doc.doctype ? '<!DOCTYPE ' + doc.doctype.name + '>\n' : '';
        if (pretty) {
          const out = [];
          prettyMarkup({childNodes: [doc.documentElement]}, 0, out);
          return {text: clip(dt + out.join('\n'), MAX_SOURCE), pretty: true};
        }
        return {text: clip(dt + doc.documentElement.outerHTML, MAX_SOURCE)};
      }
      let url = '';
      if (kind === 'script') {
        const s = sourceOf(i);
        if (!s.src) return {text: clip(s.text, MAX_SOURCE)};
        url = s.src;
      } else {
        const s = sourceOf(i);
        if (!s.href) return {text: clip(s.ownerNode ? s.ownerNode.textContent : '', MAX_SOURCE)};
        url = s.href;
      }
      win.fetch(url, {cache: 'force-cache', credentials: 'same-origin'}).then(r => r.text()).then(
        text => say({ev: 'source', req: req, text: clip(text, MAX_SOURCE)}),
        e => {
          // (Another site's style sheet that may be read as rules, if not as a file.)
          const text = kind === 'sheet' ? attempt(() => Array.from(sourceOf(i).cssRules).map(r => r.cssText).join('\n'), '') : '';
          if (text) say({ev: 'source', req: req, text: clip(text, MAX_SOURCE)});
          else say({ev: 'source', req: req, error: 'The page may not read this file (it is another site\'s, which does not share it): ' + attempt(() => String(e), '')});
        });
      return {wait: true};
    }, {error: 'It is no longer there.'});
  }

  // ---- source maps ----
  // The map of a script or style sheet (one of the page's: kind and index; or any by
  // its address, `url`, with kind "" and index -1), fetched as the page could, and said
  // when it has come: {ev: "sourcemap", req, mapUrl, map: its JSON text}, {none: true}
  // for one without a map, or {error}. Its address is the last "sourceMappingURL"
  // comment in the text, or the answer's SourceMap header; a data: address holds the
  // map itself.
  const MAX_MAP = 12000000;
  const mapComment = /(?:\/\/|\/\*)[#@][ \t]+sourceMappingURL=([^\s'"*]+)[ \t]*(?:\*\/)?[ \t]*$/gm;
  function mapAddressIn(text) {
    let m, last = '';
    mapComment.lastIndex = 0;
    while ((m = mapComment.exec(text)) !== null) last = m[1];
    return last;
  }
  function decodeDataUrl(url) {
    const comma = url.indexOf(',');
    if (comma < 0) return '';
    const head = url.slice(5, comma), body = url.slice(comma + 1);
    if (/;base64$/i.test(head)) {
      // (The world's own where it has them, else the page's.)
      const decode64 = typeof atob === 'function' ? atob : win.atob.bind(win);
      const Decoder = typeof TextDecoder === 'function' ? TextDecoder : win.TextDecoder;
      const bytes = Uint8Array.from(decode64(body), c => c.charCodeAt(0));
      return new Decoder().decode(bytes);
    }
    return decodeURIComponent(body);
  }
  function sourceMap(kind, i, url, req) {
    return attempt(() => {
      let text = null, base = url;
      if (kind === 'script' && i >= 0) {
        const s = sourceOf(i);
        if (!s.src) { text = s.text; base = doc.URL; } else base = s.src;
      } else if (kind === 'sheet' && i >= 0) {
        const s = sourceOf(i);
        if (!s.href) { text = s.ownerNode ? s.ownerNode.textContent : ''; base = doc.URL; } else base = s.href;
      }
      const fromText = (t, header) => {
        const at = (header || '').trim() || mapAddressIn(t || '');
        if (!at) { say({ev: 'sourcemap', req: req, none: true}); return; }
        const mapUrl = attempt(() => new URL(at, base).href, '');
        if (!mapUrl) { say({ev: 'sourcemap', req: req, error: 'The map\'s address can\'t be read: ' + at}); return; }
        if (/^data:/i.test(mapUrl)) {
          const map = attempt(() => decodeDataUrl(mapUrl), null);
          if (map === null) say({ev: 'sourcemap', req: req, error: 'The map in the file can\'t be read.'});
          else say({ev: 'sourcemap', req: req, mapUrl: base, map: clip(map, MAX_MAP)});
          return;
        }
        win.fetch(mapUrl, {credentials: 'same-origin'})
          .then(r => r.ok ? r.text() : Promise.reject(new Error('HTTP ' + r.status)))
          .then(map => say({ev: 'sourcemap', req: req, mapUrl: mapUrl, map: clip(map, MAX_MAP)}),
                e => say({ev: 'sourcemap', req: req, mapUrl: mapUrl, error: 'The map could not be fetched (' + mapUrl + '): ' + attempt(() => String(e && e.message || e), '')}));
      };
      if (text !== null) { fromText(text, ''); return {wait: true}; }
      if (!base) return {none: true};
      win.fetch(base, {cache: 'force-cache', credentials: 'same-origin'})
        .then(r => r.text().then(t => fromText(t, r.headers.get('SourceMap') || r.headers.get('X-SourceMap'))))
        .catch(e => say({ev: 'sourcemap', req: req, error: 'The file could not be read: ' + attempt(() => String(e && e.message || e), '')}));
      return {wait: true};
    }, {error: 'It is no longer there.'});
  }
  // A file by its address (an original source a map names but doesn't hold), fetched
  // as the page could: {ev: "fetched", req, text or error}.
  function fetchText(url, req) {
    return attempt(() => {
      win.fetch(url, {cache: 'force-cache', credentials: 'same-origin'})
        .then(r => r.ok ? r.text() : Promise.reject(new Error('HTTP ' + r.status)))
        .then(t => say({ev: 'fetched', req: req, text: clip(t, MAX_SOURCE)}),
              e => say({ev: 'fetched', req: req, error: 'It could not be fetched (' + url + '): ' + attempt(() => String(e && e.message || e), '')}));
      return {wait: true};
    }, {error: 'It could not be fetched.'});
  }

  // ---- fonts: the font viewer ----
  // The faces an element's text is drawn with (the engine's own list: what was
  // drawn, fallbacks included), with the element's font properties and a bit of its
  // text for the previews. With `all`, the faces of the whole document.
  const FONT_PROPS = ['font-family', 'font-size', 'line-height', 'letter-spacing', 'font-weight', 'font-style', 'font-stretch', 'font-variation-settings', 'font-optical-sizing'];
  function fonts(id, all) {
    const n = all ? doc.documentElement : nodeOf(id);
    if (!n || n.nodeType !== 1 || typeof g.__kwebUsedFonts !== 'function') return null;
    const out = {faces: attempt(() => JSON.parse(g.__kwebUsedFonts(n)), null) || []};
    if (!all) {
      const cs = attempt(() => n.ownerDocument.defaultView.getComputedStyle(n), null);
      out.props = {};
      for (const p of FONT_PROPS) out.props[p] = cs ? attempt(() => cs.getPropertyValue(p), '') : '';
      out.sample = clip(String(attempt(() => n.innerText || n.textContent || '', '')).replace(/\s+/g, ' ').trim(), 80);
    }
    return out;
  }
  // A web font's file, for a preview of it in the tools: fetched by the page (from
  // its cache, as the font was), said later as {ev: 'fontData', req, data: a data:
  // address} or {…, error}.
  const MAX_FONT = 8 * 1024 * 1024;
  function fontData(url, req) {
    return attempt(() => {
      win.fetch(url, {cache: 'force-cache', credentials: 'same-origin'})
        .then(r => r.ok ? r.arrayBuffer() : Promise.reject(new Error('HTTP ' + r.status)))
        .then(b => {
          if (b.byteLength > MAX_FONT) throw new Error('too large');
          const bytes = new Uint8Array(b);
          let bin = '';
          for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
          say({ev: 'fontData', req: req, data: 'data:application/font;base64,' + win.btoa(bin)});
        })
        .catch(e => say({ev: 'fontData', req: req, error: attempt(() => String(e && e.message || e), 'failed')}));
      return {wait: true};
    }, {error: 'It could not be fetched.'});
  }

  // ---- completing what is typed in the console ----
  // The names a value has, for the console's completion: from a kept value (the page's
  // global, handed over by the console) along `path`, the names of what that leads to,
  // its prototypes' too. {names: [[name, 1 for a function]]}, {gone: true} where the kept
  // value is no longer kept, {names: []} where the path can't be followed. A step is
  // followed through a data property, or a getter of the browser's own (document.body):
  // a getter of the page's is not called, as it could do anything. {missing: true} where
  // the path's first name isn't a property of the value (a let or const of the page).
  const MAX_NAMES = 3000;
  function complete(id, path) {
    const o = objs.get(id);
    if (!o) return {gone: true};
    let v = o.v;
    for (let i = 0; i < path.length; i++) {
      const k = path[i];
      if (v === null || v === undefined) return {names: []};
      let d = null;
      for (let p = Object(v); p && !d; p = attempt(() => Object.getPrototypeOf(p), null)) d = attempt(() => Object.getOwnPropertyDescriptor(p, k), null);
      if (!d) return i === 0 ? {names: [], missing: true} : {names: []};
      if ('value' in d) v = d.value;
      else if (d.get && attempt(() => /\{\s*\[native code\]\s*\}$/.test(Function.prototype.toString.call(d.get)), false)) {
        try { v = Reflect.apply(d.get, v, []); } catch (e) { return {names: []}; }
      } else return {names: []};
    }
    if (v === null || v === undefined) return {names: []};
    const seen = new Set(), names = [];
    for (let p = Object(v), depth = 0; p && depth < 30 && names.length < MAX_NAMES; p = attempt(() => Object.getPrototypeOf(p), null), depth++) {
      for (const n of attempt(() => Object.getOwnPropertyNames(p), [])) {
        if (seen.has(n)) continue;
        seen.add(n);
        // (Not an array's or a list's places, nor Kite's own names in the page.)
        if (/^\d+$/.test(n) || /^__(kdt|kite|kweb)/.test(n)) continue;
        const d = attempt(() => Object.getOwnPropertyDescriptor(p, n), null);
        names.push([n, d && typeof d.value === 'function' ? 1 : 0]);
      }
    }
    return {names: names};
  }

  // ---- what the tools call ----
  const text = v => v === undefined ? 'null' : JSON.stringify(v);
  const api = {
    hello: () => text({token: token, url: doc.URL}),
    // An address in a node's attribute, made whole against the node's base (to open it, and for
    // the preview of a picture the pointer is on in the tree); null if it is none.
    resolveUrl: (id, value) => {
      const n = nodeOf(id);
      value = whole(n, String(value));
      return text(attempt(() => new URL(String(value).trim(), (n && n.baseURI) || doc.baseURI).href, null));
    },
    props: id => text(props(id)),
    complete: (id, path) => text(complete(id, path || [])),
    getter: (id, key, symbol) => text(getter(id, key, symbol)),
    release: () => { objs.clear(); return 'true'; },
    root: () => text(root()),
    children: id => text(children(id)),
    pathTo: id => text(pathTo(id)),
    mark: (x, y) => text(mark(x, y)),
    marked: () => text(marked()),
    box: id => { const n = nodeOf(id); return text(n ? boxOf(n) : null); },
    boxAt: (x, y) => text(boxAt(x, y)),
    detail: id => text(detail(id)),
    computed: id => text(computed(id)),
    setDecl: (rid, id, name, value, important) => text(setDecl(rid, id, name, value, important)),
    setComputed: (id, name, value) => text(setComputed(id, name, value)),
    setAttr: (id, name, value) => text(setAttr(id, name, value)),
    tagText: id => text(tagText(id)),
    setTag: (id, t) => text(setTag(id, t)),
    textOf: id => text(textOf(id)),
    setTextOf: (id, value) => text(setTextOf(id, value)),
    outer: id => text(outer(id)),
    markup: id => text(markup(id)),
    setOuter: (id, html) => text(setOuter(id, html)),
    remove: id => text(remove(id)),
    scrollTo: id => text(scrollTo(id)),
    selector: id => text(selector(id)),
    store: id => text(store(id)),
    nodeValue: id => text(nodeValueOf(id)),
    find: q => text(find(q)),
    pick: on => text(pick(on)),
    observe: (on, unseen) => text(observe(on, unseen)),
    storage: () => text(storage()),
    storageSet: (area, key, value, was, expires) => text(storageSet(area, key, value, was, expires)),
    storageRemove: (area, key) => text(storageRemove(area, key)),
    storageClear: area => text(storageClear(area)),
    perf: () => text(perf()),
    stats: () => text(stats()),
    sources: () => text(sources()),
    sourceText: (kind, i, req, pretty) => text(sourceText(kind, i, req, pretty)),
    sourceMap: (kind, i, url, req) => text(sourceMap(kind, i, url, req)),
    fetchText: (url, req) => text(fetchText(url, req)),
    fonts: (id, all) => text(fonts(id, all)),
    fontData: (url, req) => text(fontData(url, req)),
    // The tools are closed: nothing stays behind.
    bye: () => {
      pick(false);
      observe(false);
      objs.clear();
      win.removeEventListener('pagehide', onHide);
      win.removeEventListener('pageshow', onShow);
      delete g.__kdt;
      delete g.__kwebFormat;
      return 'true';
    },
  };
  // (A function of the tools that throws answers with why, not with nothing.)
  for (const name of Object.keys(api)) {
    const f = api[name];
    api[name] = function () {
      try { return f.apply(null, arguments); } catch (e) { return JSON.stringify({failed: attempt(() => String(e), 'failed')}); }
    };
  }
  // (Numbers of objects, nodes and sources are this document's: the tools ask with its token.)
  api.token = token;
  Object.defineProperty(g, '__kdt', {value: api, configurable: true});
  Object.defineProperty(g, '__kwebFormat', {value: format, configurable: true, writable: true});
  return 'ready';
})(globalThis);
