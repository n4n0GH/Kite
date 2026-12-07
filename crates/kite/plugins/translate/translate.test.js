'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const src = fs.readFileSync(path.join(__dirname, 'translate.js'), 'utf8').replace('.pragma library', '');
const T = new Function(src + '\nreturn {defaultTarget, size, clip, place};')();
const plugin = JSON.parse(fs.readFileSync(path.join(__dirname, 'plugin.json'), 'utf8'));

test('the default target is the desktop language, if there are models for it', () => {
  const codes = ['de', 'en', 'fr', 'nb', 'zh-Hans', 'zh-Hant'];
  assert.strictEqual(T.defaultTarget('de_DE', codes), 'de');
  assert.strictEqual(T.defaultTarget('de_AT.UTF-8', codes), 'de');
  assert.strictEqual(T.defaultTarget('fr', codes), 'fr');
  assert.strictEqual(T.defaultTarget('zh_CN', codes), 'zh-Hans');
  assert.strictEqual(T.defaultTarget('zh_TW', codes), 'zh-Hant');
  assert.strictEqual(T.defaultTarget('no_NO', codes), 'nb');
  assert.strictEqual(T.defaultTarget('en_US', codes), 'en');
  assert.strictEqual(T.defaultTarget('kl_GL', codes), 'en');
  assert.strictEqual(T.defaultTarget('', []), 'en');
});

test('sizes', () => {
  assert.strictEqual(T.size(23456789), '23 MB');
  assert.strictEqual(T.size(800000), '800 KB');
  assert.strictEqual(T.size(10), '1 KB');
});

test('the text is trimmed and kept in bounds', () => {
  assert.deepStrictEqual(T.clip('  hello \n', 10), {text: 'hello', cut: false});
  assert.deepStrictEqual(T.clip('abcdef', 3), {text: 'abc', cut: true});
  assert.deepStrictEqual(T.clip(undefined, 3), {text: '', cut: false});
});

test('the panel stays inside the page', () => {
  assert.deepStrictEqual(T.place(500, 100, 400, 200, 1000, 800, 8), {x: 300, y: 108});
  // near the bottom: above the point
  assert.deepStrictEqual(T.place(500, 700, 400, 200, 1000, 800, 8), {x: 300, y: 492});
  // near the left and right edges
  assert.strictEqual(T.place(10, 100, 400, 200, 1000, 800, 8).x, 8);
  assert.strictEqual(T.place(990, 100, 400, 200, 1000, 800, 8).x, 592);
  // an area smaller than the panel: at the margin
  assert.deepStrictEqual(T.place(50, 50, 400, 200, 300, 150, 8), {x: 8, y: 8});
});

test('the manifest', () => {
  assert.strictEqual(plugin.id, 'translate');
  assert.strictEqual(plugin.defaultEnabled, false);
  assert.deepStrictEqual(Object.keys(plugin.settings).sort(), ['askBeforeDownload', 'target']);
});
