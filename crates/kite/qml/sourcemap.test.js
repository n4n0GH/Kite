// Run with: node --test crates/kite/qml/sourcemap.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const src = fs.readFileSync(__dirname + '/sourcemap.js', 'utf8').replace('.pragma library', '');
const M = new Function(src + '\nreturn {resolve, decodeMappings, parse, lookup, mapStack, shortName};')();

// The one of the tools' script in the page.
const page = fs.readFileSync(__dirname + '/../src/js/kweb_devtools.js', 'utf8');
const mapAddress = new Function(page.match(/  const mapComment = [\s\S]*?\n  }\n/)[0] + '\nreturn mapAddressIn;')();

// A map made by hand: out.js line 1 "var a=1;function b(){throw new Error}" from
// src/a.ts lines 1 and 3. Segments: col 0 -> a.ts 1:0; col 8 -> a.ts 3:0 name "b";
// col 22 -> a.ts 3:14.
// VLQ: [0,0,0,0] = AAAA; [8,0,2,0,0] = QAEAA; [14,0,0,14] = cAAc.
const MAP = JSON.stringify({version: 3, file: 'out.js', sources: ['a.ts'], sourceRoot: 'src',
  names: ['b'], mappings: 'AAAA,QAEAA,cAAc', sourcesContent: ['let a = 1\n\nfunction b() { throw new Error() }']});

test('mappings are decoded into segments, columns from the line start', () => {
  assert.deepStrictEqual(M.decodeMappings('AAAA,QAEAA,cAAc;AACA'), [[[0, 0, 0, 0], [8, 0, 2, 0, 0], [22, 0, 2, 14]], [[0, 0, 3, 14]]]);
});

test('negative values and long numbers', () => {
  // [0,0,10,0] then [5,0,-3,0]: K is 10 << 1 = 20 -> "U"; -3 is 7 -> "H".
  assert.deepStrictEqual(M.decodeMappings('AAUA,KAHA'), [[[0, 0, 10, 0], [5, 0, 7, 0]]]);
  // 1000 = 0b1111101000: as VLQ "w+B".
  assert.deepStrictEqual(M.decodeMappings('w+BAAA'), [[[1000, 0, 0, 0]]]);
});

test('sources are resolved against the root and the map', () => {
  const m = M.parse(MAP, 'https://site.test/js/out.js.map');
  assert.deepStrictEqual(m.sources, ['https://site.test/js/src/a.ts']);
  assert.strictEqual(m.contents[0].startsWith('let a'), true);
});

test('a place maps to the segment at or before it (engine columns from 1)', () => {
  const m = M.parse(MAP, 'https://site.test/out.js.map');
  assert.deepStrictEqual(M.lookup(m, 1, 1), {source: 'https://site.test/src/a.ts', index: 0, line: 1, column: 1, name: undefined});
  assert.deepStrictEqual(M.lookup(m, 1, 9), {source: 'https://site.test/src/a.ts', index: 0, line: 3, column: 1, name: 'b'});
  assert.strictEqual(M.lookup(m, 1, 30).line, 3);
  assert.strictEqual(M.lookup(m, 1, 30).column, 15);
  assert.strictEqual(M.lookup(m, 2, 1), null);
});

test('addresses resolve like a browser', () => {
  assert.strictEqual(M.resolve('x.map', 'https://a.test/js/app.js'), 'https://a.test/js/x.map');
  assert.strictEqual(M.resolve('../src/x.ts', 'https://a.test/js/maps/app.js.map'), 'https://a.test/js/src/x.ts');
  assert.strictEqual(M.resolve('/x.map', 'https://a.test/js/app.js?v=2'), 'https://a.test/x.map');
  assert.strictEqual(M.resolve('//cdn.test/x.map', 'https://a.test/app.js'), 'https://cdn.test/x.map');
  assert.strictEqual(M.resolve('webpack://app/./src/x.ts', 'https://a.test/app.js'), 'webpack://app/./src/x.ts');
});

test("the map's address is the last comment's, or the header's", () => {
  assert.strictEqual(mapAddress('a()\n//# sourceMappingURL=one.map\nb()\n//# sourceMappingURL=two.map\n'), 'two.map');
  assert.strictEqual(mapAddress('.a{}\n/*# sourceMappingURL=s.css.map */'), 's.css.map');
  assert.strictEqual(mapAddress('x()\n//@ sourceMappingURL=old.map'), 'old.map');
  assert.strictEqual(mapAddress('var s = "//# sourceMappingURL=no.map" + x;'), '');
});

test('an index map looks in the section the place is in', () => {
  const inner = JSON.parse(MAP);
  const index = JSON.stringify({version: 3, sections: [{offset: {line: 0, column: 0}, map: inner}, {offset: {line: 10, column: 0}, map: Object.assign({}, inner, {sources: ['b.ts']})}]});
  const m = M.parse(index, 'https://site.test/out.js.map');
  assert.deepStrictEqual(m.sources, ['https://site.test/src/a.ts', 'https://site.test/src/b.ts']);
  assert.strictEqual(M.lookup(m, 1, 9).source, 'https://site.test/src/a.ts');
  const second = M.lookup(m, 11, 9);
  assert.strictEqual(second.source, 'https://site.test/src/b.ts');
  assert.strictEqual(second.index, 1);
  assert.strictEqual(second.line, 3);
});

test('a stack gets the original place of each frame a map knows', () => {
  const m = M.parse(MAP, 'https://site.test/out.js.map');
  const stack = '    b@https://site.test/out.js:1:23\n    @https://site.test/other.js:4:2';
  const out = M.mapStack(stack, u => u === 'https://site.test/out.js' ? m : null);
  assert.strictEqual(out, '    b@https://site.test/out.js:1:23  → src/a.ts:3:15\n    @https://site.test/other.js:4:2');
});

test("short names: a bundler's address, a site's", () => {
  assert.strictEqual(M.shortName('webpack://app/./src/x.ts'), 'src/x.ts');
  assert.strictEqual(M.shortName('https://a.test/src/x.ts'), 'src/x.ts');
  assert.strictEqual(M.shortName('a.ts'), 'a.ts');
});

test('what is no map is null', () => {
  assert.strictEqual(M.parse('not json', 'x'), null);
  assert.strictEqual(M.parse('{"version":3}', 'x'), null);
  assert.strictEqual(M.parse(")]}'\n" + MAP, 'https://s.test/m.map').sources.length, 1);
});
