// Run with: node --test crates/kite/qml/consolecomplete.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const src = fs.readFileSync(__dirname + '/consolecomplete.js', 'utf8').replace('.pragma library', '');
const C = new Function(src + '\nreturn {context, rank, declared, infer, KEYWORDS};')();

test('a name on its own completes from the global', () => {
  assert.deepStrictEqual(C.context('docu'), {path: [], prefix: 'docu', start: 0, dotted: false});
  assert.deepStrictEqual(C.context('x = 1 + Ma'), {path: [], prefix: 'Ma', start: 8, dotted: false});
  assert.deepStrictEqual(C.context(''), {path: [], prefix: '', start: 0, dotted: false});
});

test('after a dot, the chain before it is the path', () => {
  assert.deepStrictEqual(C.context('document.body.st'), {path: ['document', 'body'], prefix: 'st', start: 14, dotted: true});
  assert.deepStrictEqual(C.context('document.'), {path: ['document'], prefix: '', start: 9, dotted: true});
  assert.deepStrictEqual(C.context('a?.b[0]["c d"][\'e\'].'), {path: ['a', 'b', '0', 'c d', 'e'], prefix: '', start: 20, dotted: true});
  assert.deepStrictEqual(C.context('window.location.hr'), {path: ['location'], prefix: 'hr', start: 16, dotted: true});
  assert.deepStrictEqual(C.context('return foo.ba'), {path: ['foo'], prefix: 'ba', start: 11, dotted: true});
});

test('nothing in strings, comments, numbers, or after a call', () => {
  assert.strictEqual(C.context('"document.bo'), null);
  assert.strictEqual(C.context('`a ${x} document.bo'), null);
  assert.strictEqual(C.context('// document.bo'), null);
  assert.strictEqual(C.context('1.5'), null);
  assert.strictEqual(C.context('f().ba'), null);
  // (A template's ${…} is code.)
  assert.deepStrictEqual(C.context('`a ${document.ti'), {path: ['document'], prefix: 'ti', start: 14, dotted: true});
});

test('ranking: as typed first, then other case, then containing; _ last', () => {
  const names = [['toString', 1], ['title', 0], ['Title', 0], ['_tiny', 0], ['getTime', 1], ['tick', 0]];
  assert.deepStrictEqual(C.rank(names, 'ti', 10).map(e => e.n), ['tick', 'title', 'Title', 'getTime', '_tiny']);
  assert.deepStrictEqual(C.rank(names, '', 3).map(e => e.n), ['Title', 'getTime', 'tick']);
  assert.deepStrictEqual(C.rank(names, 'to', 10)[0], {n: 'toString', f: 1});
});

test('names declared by the console code', () => {
  assert.deepStrictEqual(C.declared('let a = 1; const b = 2\nclass C {}\nfunction f() { let inner = 1 }'), ['a', 'b', 'C', 'f', 'inner']);
  assert.deepStrictEqual(C.declared('const {x, y: z, w = 2} = o'), ['x', 'z', 'w']);
});

test('none of what Qt\'s JavaScript lacks', () => {
  assert.ok(!/\.(trimEnd|trimStart|replaceAll|at)\(/.test(src));
});

test('after a literal: its kind\'s prototype', () => {
  const p = t => { const c = C.context(t); return c && c.path.join('.'); };
  assert.strictEqual(p('"abc".to'), 'String.prototype');
  assert.strictEqual(p("x = `a${b}`."), 'String.prototype');
  assert.strictEqual(p('[1, [2], {a: 3}].ma'), 'Array.prototype');
  assert.strictEqual(p('return [1].'), 'Array.prototype');
  assert.strictEqual(p('1.5.toF'), 'Number.prototype');
  assert.strictEqual(p('0xff.'), 'Number.prototype');
  assert.strictEqual(p('/a[/]b/g.te'), 'RegExp.prototype');
  // (An index, not a list.)
  assert.strictEqual(p('a[0].'), 'a.0');
  assert.strictEqual(p('10.'), null);
});

test('what a name declared in the code being typed holds', () => {
  assert.deepStrictEqual(C.infer('let s = "abc";\n', 's'), {path: ['String', 'prototype'], keys: []});
  assert.deepStrictEqual(C.infer('const o = {a: 1, "b c": [1, {d: 2}], e, f() {}, get g() {}}\n', 'o'), {path: ['Object', 'prototype'], keys: ['a', 'b c', 'e', 'f', 'g']});
  assert.deepStrictEqual(C.infer('const m = new Map()', 'm'), {path: ['Map', 'prototype'], keys: []});
  assert.deepStrictEqual(C.infer('const b = window.document.body;', 'b'), {path: ['document', 'body'], keys: []});
  assert.deepStrictEqual(C.infer('let f = (x) => x', 'f'), {path: ['Function', 'prototype'], keys: []});
  assert.deepStrictEqual(C.infer('function go() {}', 'go'), {path: ['Function', 'prototype'], keys: []});
  assert.strictEqual(C.infer('const r = fetch(u)', 'r'), null);
  assert.strictEqual(C.infer('', 'x'), null);
});
