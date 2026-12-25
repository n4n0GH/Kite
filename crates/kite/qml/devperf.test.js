// Run with: node --test crates/kite/qml/devperf.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const src = fs.readFileSync(__dirname + '/devperf.js', 'utf8').replace('.pragma library', '');
const P = new Function(src + '\nreturn {KEPT, sample, rates, pushed, percent, bytes, count, scaleTop};')();

const kite = (at, thread, all, frames) => ({at: at, thread: thread, kite: all, rssKb: 1000, cores: 8});
const page = (thread) => ({thread: thread, heap: 5e6, documents: 2, nodes: 1200, frames: 1, resources: 30, transferred: 200000});

test('rates: a thread busy half the second, Kite one and a half cores, 30 frames', () => {
  const a = P.sample(page(77), kite(1000, 400, 2000), 10);
  const b = P.sample(page(77), kite(2000, 900, 3500), 40);
  const r = P.rates(a, b);
  assert.strictEqual(r.thread, 50);
  assert.strictEqual(r.kite, 150);
  assert.strictEqual(r.fps, 30);
});

test('rates: none at first, none across another thread, none without time', () => {
  const a = P.sample(page(77), kite(1000, 400, 2000), 10);
  assert.strictEqual(P.rates(null, a), null);
  const other = P.sample(page(78), kite(2000, 5, 2500), 20);
  assert.strictEqual(P.rates(a, other).thread, null);
  assert.strictEqual(P.rates(a, other).kite, 50);
  assert.strictEqual(P.rates(a, P.sample(page(77), kite(1000, 400, 2000), 10)), null);
});

test('a sample has the memory of the site\'s process, or none', () => {
  assert.strictEqual(P.sample(page(77), {at: 1, siteKb: 5000, processes: 3}, 0).siteKb, 5000);
  assert.strictEqual(P.sample(page(77), {at: 1, siteKb: 5000, processes: 3}, 0).processes, 3);
  assert.strictEqual(P.sample(page(77), kite(1, 2, 3), 0).siteKb, 0);
});

test('rates: a thread Kite could not read (gone) gives no figure', () => {
  const a = P.sample(page(77), {at: 1000, thread: null, kite: 10}, 0);
  const b = P.sample(page(77), {at: 2000, thread: null, kite: 20}, 0);
  assert.strictEqual(P.rates(a, b).thread, null);
});

test('pushed keeps a minute', () => {
  let list = [];
  for (let i = 0; i < 100; i++) list = P.pushed(list, i);
  assert.strictEqual(list.length, P.KEPT);
  assert.strictEqual(list[list.length - 1], 99);
  assert.strictEqual(list[0], 40);
});

test('figures written', () => {
  assert.strictEqual(P.percent(3.14159), '3.1 %');
  assert.strictEqual(P.percent(87.6), '88 %');
  assert.strictEqual(P.percent(null), '–');
  assert.strictEqual(P.bytes(512), '512 B');
  assert.strictEqual(P.bytes(5 * 1024 * 1024), '5.0 MB');
  assert.strictEqual(P.bytes(300 * 1024 * 1024), '300 MB');
  assert.strictEqual(P.count(1234567), '1,234,567');
});

test('scale tops read well', () => {
  assert.strictEqual(P.scaleTop([3, 7, 42], 10), 50);
  assert.strictEqual(P.scaleTop([0.2], 10), 10);
  assert.strictEqual(P.scaleTop([null, 120], 100), 200);
  assert.strictEqual(P.scaleTop([61], 60), 100);
});

test('no names Qt lacks', () => {
  const code = src.split('\n').filter(l => !l.trim().startsWith('//')).join('\n');
  for (const name of ['trimEnd', 'trimStart', 'replaceAll', '.at(']) assert.ok(!code.includes(name), name);
});
