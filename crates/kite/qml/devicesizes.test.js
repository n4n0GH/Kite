// Run with: node --test crates/kite/qml/devicesizes.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const src = fs.readFileSync(__dirname + '/devicesizes.js', 'utf8').replace('.pragma library', '');
const D = new Function(src + '\nreturn {DEVICES, RATIOS, AGENTS, parse, format, deviceOf, nameOf, turned, fit, dragged, userAgent, agentOf};')();

test('a size from its setting and back, kept within bounds', () => {
  assert.deepStrictEqual(D.parse('393 852 3'), {w: 393, h: 852, dpr: 3, ua: '', touch: false});
  assert.deepStrictEqual(D.parse('393 852 3 iphone touch'), {w: 393, h: 852, dpr: 3, ua: 'iphone', touch: true});
  assert.deepStrictEqual(D.parse('1024x768'), {w: 1024, h: 768, dpr: 1, ua: '', touch: false});
  assert.deepStrictEqual(D.parse(''), {w: 375, h: 667, dpr: 2, ua: 'iphone', touch: true});
  assert.deepStrictEqual(D.parse('10 99999 9 nokia touch'), {w: 200, h: 4000, dpr: 4, ua: '', touch: true});
  assert.strictEqual(D.format({w: 412.4, h: 915, dpr: 2.625, ua: 'android', touch: true}), '412 915 2.625 android touch');
  assert.strictEqual(D.format({w: 1366, h: 768, dpr: 1, ua: '', touch: false}), '1366 768 1 own mouse');
  for (const size of [{w: 820, h: 1180, dpr: 2, ua: 'ipad', touch: true}, {w: 1366, h: 768, dpr: 1, ua: '', touch: false}])
    assert.deepStrictEqual(D.parse(D.format(size)), size);
});

test('the device a size is, upright or turned', () => {
  assert.strictEqual(D.nameOf({w: 393, h: 852, dpr: 3}), 'iPhone 15');
  assert.strictEqual(D.nameOf({w: 852, h: 393, dpr: 3}), 'iPhone 15, turned');
  assert.strictEqual(D.nameOf({w: 393, h: 852, dpr: 2}), 'Responsive');
  assert.strictEqual(D.nameOf({w: 500, h: 500, dpr: 1}), 'Responsive');
  assert.deepStrictEqual(D.turned({w: 375, h: 667, dpr: 2, ua: 'iphone', touch: true}), {w: 667, h: 375, dpr: 2, ua: 'iphone', touch: true});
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
  assert.deepStrictEqual(D.dragged({w: 400, h: 600, dpr: 2, ua: 'android', touch: true}, 50, 0, 1), {w: 500, h: 600, dpr: 2, ua: 'android', touch: true});
  assert.deepStrictEqual(D.dragged({w: 400, h: 600, dpr: 2}, 0, 30, 0.5), {w: 400, h: 660, dpr: 2});
  assert.deepStrictEqual(D.dragged({w: 400, h: 600, dpr: 2}, -500, -900, 1), {w: 200, h: 200, dpr: 2});
});

test('none of what Qt\'s JavaScript lacks', () => {
  assert.ok(!/\.(trimEnd|trimStart|replaceAll|at)\(/.test(src));
});

test('the user agent a device sends', () => {
  const dec2026 = Date.UTC(2026, 11, 8);
  assert.strictEqual(D.userAgent('iphone', dec2026), 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Mobile/15E148 Safari/604.1');
  assert.ok(D.userAgent('ipad', dec2026).startsWith('Mozilla/5.0 (iPad; CPU OS 18_6 like Mac OS X)'));
  // (Chrome 140 on 2025-09-02, one more every four weeks.)
  assert.ok(D.userAgent('android', Date.UTC(2025, 8, 2)).includes('Chrome/140.0.0.0 Mobile Safari/537.36'));
  assert.ok(D.userAgent('android', Date.UTC(2025, 8, 30)).includes('Chrome/141.0.0.0'));
  assert.ok(D.userAgent('android', dec2026).includes('Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/156.0.0.0'));
  assert.ok(D.userAgent('android', 0).includes('Chrome/140.'));
  assert.strictEqual(D.userAgent('', dec2026), '');
  // (Every device's agent is one of the list.)
  for (const d of D.DEVICES) assert.strictEqual(D.agentOf(d.ua), d.ua, d.name);
});
