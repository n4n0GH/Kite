// Run with: node --test crates/kite/qml/devicesizes.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const src = fs.readFileSync(__dirname + '/devicesizes.js', 'utf8').replace('.pragma library', '');
const D = new Function(src + '\nreturn {DEVICES, RATIOS, parse, format, deviceOf, nameOf, turned, fit, dragged};')();

test('a size from its setting and back, kept within bounds', () => {
  assert.deepStrictEqual(D.parse('393 852 3'), {w: 393, h: 852, dpr: 3});
  assert.deepStrictEqual(D.parse('1024x768'), {w: 1024, h: 768, dpr: 1});
  assert.deepStrictEqual(D.parse(''), {w: 375, h: 667, dpr: 2});
  assert.deepStrictEqual(D.parse('10 99999 9'), {w: 200, h: 4000, dpr: 4});
  assert.strictEqual(D.format({w: 412.4, h: 915, dpr: 2.625}), '412 915 2.625');
  assert.deepStrictEqual(D.parse(D.format({w: 820, h: 1180, dpr: 2})), {w: 820, h: 1180, dpr: 2});
});

test('the device a size is, upright or turned', () => {
  assert.strictEqual(D.nameOf({w: 393, h: 852, dpr: 3}), 'iPhone 15');
  assert.strictEqual(D.nameOf({w: 852, h: 393, dpr: 3}), 'iPhone 15, turned');
  assert.strictEqual(D.nameOf({w: 393, h: 852, dpr: 2}), 'Responsive');
  assert.strictEqual(D.nameOf({w: 500, h: 500, dpr: 1}), 'Responsive');
  assert.deepStrictEqual(D.turned({w: 375, h: 667, dpr: 2}), {w: 667, h: 375, dpr: 2});
  // (Every device is found as itself, and none twice.)
  D.DEVICES.forEach((d, i) => assert.strictEqual(D.deviceOf(d), i, d.name));
});

test('fitting a page into the room there is', () => {
  // (Room enough: as large as it is, in the middle.)
  assert.deepStrictEqual(D.fit({w: 375, h: 667}, 1000, 800, 10), {scale: 1, w: 375, h: 667, x: 313, y: 67});
  // (Too tall: made smaller, the margin kept.)
  const f = D.fit({w: 1024, h: 1366}, 1000, 703, 10);
  assert.strictEqual(f.scale, 0.5);
  assert.deepStrictEqual([f.w, f.h, f.x, f.y], [512, 683, 244, 10]);
  // (Too wide.)
  assert.strictEqual(D.fit({w: 1920, h: 1080}, 980, 2000, 10).scale, 0.5);
});

test('dragging an edge: by what it moved on the screen', () => {
  assert.deepStrictEqual(D.dragged({w: 400, h: 600, dpr: 2}, 50, 0, 1), {w: 500, h: 600, dpr: 2});
  assert.deepStrictEqual(D.dragged({w: 400, h: 600, dpr: 2}, 0, 30, 0.5), {w: 400, h: 660, dpr: 2});
  assert.deepStrictEqual(D.dragged({w: 400, h: 600, dpr: 2}, -500, -900, 1), {w: 200, h: 200, dpr: 2});
});

test('none of what Qt\'s JavaScript lacks', () => {
  assert.ok(!/\.(trimEnd|trimStart|replaceAll|at)\(/.test(src));
});
