// Run with: node --test crates/kite/qml/designgrid.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const src = fs.readFileSync(__dirname + '/designgrid.js', 'utf8').replace('.pragma library', '');
const G = new Function(src + '\nreturn {columns, custom, describe, rulerSteps, majorEvery, snap, withGuide, PRESETS};')();

test('Bootstrap: the container of each breakpoint, columns of its width', () => {
  // (At 1140: a column of 95 with 12 of padding at each side.)
  const g = G.columns('bootstrap', 1280);
  assert.deepStrictEqual([g.count, g.gutter, g.left, g.width, g.body], [12, 24, 82, 71, 1116]);
  assert.strictEqual(G.columns('bootstrap', 1400).body, 1320 - 24);
  assert.strictEqual(G.columns('bootstrap', 1000).body, 960 - 24);
  assert.strictEqual(G.columns('bootstrap', 800).body, 720 - 24);
  assert.strictEqual(G.columns('bootstrap', 600).body, 540 - 24);
  // (Under 576 the container is the page.)
  assert.deepStrictEqual([G.columns('bootstrap', 400).left, G.columns('bootstrap', 400).body], [12, 376]);
});

test('Material: 4, 8 and 12 columns by the page\'s width', () => {
  let g = G.columns('material', 360);
  assert.deepStrictEqual([g.count, g.gutter, g.left, g.width], [4, 16, 16, 70]);
  g = G.columns('material', 800);
  assert.deepStrictEqual([g.count, g.gutter, g.left, g.body], [8, 24, 32, 736]);
  g = G.columns('material', 1000);
  assert.deepStrictEqual([g.count, g.left, g.body], [12, 80, 840]);
  g = G.columns('material', 1300);
  assert.deepStrictEqual([g.count, g.left, g.body], [12, 200, 900]);
  g = G.columns('material', 1600);
  assert.deepStrictEqual([g.count, g.left, g.body], [12, 280, 1040]);
});

test('960 Grid: columns of 60 or 40, centred', () => {
  let g = G.columns('960-12', 1280);
  assert.deepStrictEqual([g.count, g.gutter, g.left, g.width], [12, 20, 170, 60]);
  g = G.columns('960-16', 960);
  assert.deepStrictEqual([g.count, g.left, g.width], [16, 10, 40]);
});

test('Tailwind: the container of each breakpoint, and max-w-7xl with its padding', () => {
  let g = G.columns('tailwind', 1280);
  assert.deepStrictEqual([g.count, g.gutter, g.left, g.body, g.label], [12, 16, 0, 1280, 'Tailwind · xl · container 1280']);
  assert.deepStrictEqual([G.columns('tailwind', 1920).left, G.columns('tailwind', 1920).body], [192, 1536]);
  assert.strictEqual(G.columns('tailwind', 1100).body, 1024);
  assert.strictEqual(G.columns('tailwind', 800).body, 768);
  assert.strictEqual(G.columns('tailwind', 700).body, 640);
  // (Under sm the container is the page.)
  assert.deepStrictEqual([G.columns('tailwind', 400).body, G.columns('tailwind', 400).label], [400, 'Tailwind · container 400']);
  g = G.columns('tailwind-7xl', 1920);
  assert.deepStrictEqual([g.gutter, g.left, g.body, g.label], [32, 352, 1216, 'Tailwind · max-w-7xl · px-8']);
  assert.deepStrictEqual([G.columns('tailwind-7xl', 800).left, G.columns('tailwind-7xl', 800).body], [24, 752]);
  assert.deepStrictEqual([G.columns('tailwind-7xl', 640).left, G.columns('tailwind-7xl', 640).body], [24, 592]);
  // (On a phone twelve columns with gaps of 32 don't fit in 343: no grid, as for a custom one.)
  assert.strictEqual(G.columns('tailwind-7xl', 375), null);
});

test('a custom grid, and what can\'t be one', () => {
  assert.deepStrictEqual(G.custom('6, 30 40 1200'), {columns: 6, gutter: 30, margin: 40, max: 1200});
  assert.deepStrictEqual(G.custom('x'), {columns: 12, gutter: 24, margin: 24, max: 0});
  assert.deepStrictEqual(G.custom('0 -5 1 2'), {columns: 1, gutter: 0, margin: 1, max: 2});
  let g = G.columns('custom', 1600, '6 30 40 1200');
  assert.deepStrictEqual([g.count, g.left, g.width, g.body], [6, 200, 175, 1200]);
  g = G.columns('custom', 1000, '6 30 40 1200');
  assert.deepStrictEqual([g.left, g.body], [40, 920]);
  // (No room for the columns: no grid.)
  assert.strictEqual(G.columns('custom', 100, '12 24 24 0'), null);
  assert.strictEqual(G.columns('off', 1000), null);
  assert.strictEqual(G.columns('bootstrap', 0), null);
});

test('what the overlay says', () => {
  assert.strictEqual(G.describe(G.columns('bootstrap', 1280)), 'Bootstrap · container 1140 · 12 × 71 · gutter 24');
  assert.strictEqual(G.describe(null), '');
});

test('a ruler\'s steps keep numbers and lines apart at any zoom', () => {
  assert.deepStrictEqual(G.rulerSteps(1), {label: 100, tick: 10});
  assert.deepStrictEqual(G.rulerSteps(2), {label: 50, tick: 5});
  assert.deepStrictEqual(G.rulerSteps(0.5), {label: 200, tick: 20});
  assert.deepStrictEqual(G.rulerSteps(0.25), {label: 500, tick: 50});
  assert.deepStrictEqual(G.rulerSteps(5), {label: 20, tick: 2});
});

test('stronger lines of a square grid at round numbers', () => {
  assert.deepStrictEqual([4, 8, 10, 16, 20, 50, 100].map(G.majorEvery), [25, 10, 10, 5, 5, 2, 5]);
});

test('none of what Qt\'s JavaScript lacks', () => {
  assert.ok(!/\.(trimEnd|trimStart|replaceAll|at)\(/.test(src));
});

test('a guide rests on a whole pixel, or on a line that is near', () => {
  assert.strictEqual(G.snap(123.4, false, 5, 0, 0, null), 123);
  // (The square grid's lines, for both kinds of guide.)
  assert.strictEqual(G.snap(123.4, false, 5, 8, 0, null), 120);
  assert.strictEqual(G.snap(124.6, true, 5, 8, 0, null), 128);
  assert.strictEqual(G.snap(123.4, false, 2, 8, 0, null), 123);
  // (Baseline rows only for a guide at a y.)
  assert.strictEqual(G.snap(70.2, false, 5, 0, 24, null), 72);
  assert.strictEqual(G.snap(70.2, true, 5, 0, 24, null), 70);
  // (The columns' sides only for a guide at an x: Bootstrap at 1280 starts at 82, 71 wide.)
  const g = G.columns('bootstrap', 1280);
  assert.strictEqual(G.snap(80, true, 5, 0, 0, g), 82);
  assert.strictEqual(G.snap(155, true, 5, 0, 0, g), 153);
  assert.strictEqual(G.snap(80, false, 5, 0, 0, g), 80);
});

test('guides added, moved and taken out', () => {
  assert.deepStrictEqual(G.withGuide([100, 300], -1, 200), [100, 200, 300]);
  assert.deepStrictEqual(G.withGuide([100, 300], 0, 400), [300, 400]);
  assert.deepStrictEqual(G.withGuide([100, 300], 1, null), [100]);
  assert.deepStrictEqual(G.withGuide([100, 300], -1, 300), [100, 300]);
});
