// Run with: node --test crates/kite/qml/nodelinks.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const src = fs.readFileSync(__dirname + '/nodelinks.js', 'utf8').replace('.pragma library', '');
const { parts } = new Function(src + '\nreturn {parts};')();
// What is linked in a value, as "kind:address"; and nothing of the value may be lost.
const links = (element, attribute, value, attrs) => {
  const all = parts(element, attribute, value, attrs || [[attribute, value]]);
  assert.strictEqual(all.map(p => p.text).join(''), value);
  return all.filter(p => p.link).map(p => p.link + ':' + p.text);
};

test('addresses of pages, scripts and media are links, and never fetched for a preview', () => {
  assert.deepStrictEqual(links('a', 'href', 'other.html'), ['address:other.html']);
  assert.deepStrictEqual(links('a', 'href', '#top'), ['address:#top']);
  assert.deepStrictEqual(links('a', 'href', '/logout?all=1'), ['address:/logout?all=1']);
  assert.deepStrictEqual(links('link', 'href', 'dev.css', [['rel', 'stylesheet'], ['href', 'dev.css']]), ['address:dev.css']);
  for (const e of ['script', 'iframe', 'video', 'audio', 'source', 'track', 'embed']) assert.deepStrictEqual(links(e, 'src', 'foo.bar'), ['address:foo.bar'], e);
  assert.deepStrictEqual(links('form', 'action', '/search'), ['address:/search']);
  assert.deepStrictEqual(links('object', 'data', 'x.pdf'), ['address:x.pdf']);
});

test('pictures are links with a preview', () => {
  assert.deepStrictEqual(links('img', 'src', 'pic'), ['picture:pic']);
  assert.deepStrictEqual(links('video', 'poster', 'p?1'), ['picture:p?1']);
  assert.deepStrictEqual(links('link', 'href', '/fav', [['rel', 'icon'], ['href', '/fav']]), ['picture:/fav']);
  assert.deepStrictEqual(links('a', 'href', 'big.JPG?x#y'), ['picture:big.JPG?x#y']);
  assert.deepStrictEqual(links('meta', 'content', 'https://a.b/og.png'), ['picture:https://a.b/og.png']);
  assert.deepStrictEqual(links('div', 'style', 'color: red; background: url("a b.png"), url(c.png)'), ['picture:a b.png', 'picture:c.png']);
});

test('a set of pictures: each address, commas in it and all', () => {
  assert.deepStrictEqual(links('img', 'srcset', 'a.png 1x, b.png 2x'), ['picture:a.png', 'picture:b.png']);
  assert.deepStrictEqual(links('source', 'srcset', ' /w_300,h_200/a.jpg 300w,\n /w_600,h_400/a.jpg 600w '), ['picture:/w_300,h_200/a.jpg', 'picture:/w_600,h_400/a.jpg']);
  assert.deepStrictEqual(links('img', 'srcset', 'a.png, b.png'), ['picture:a.png', 'picture:b.png']);
  assert.deepStrictEqual(links('img', 'srcset', 'data:image/png;base64,AAAA 2x'), ['picture:data:image/png;base64,AAAA']);
  assert.deepStrictEqual(links('img', 'srcset', ' , '), []);
});

test('whole addresses anywhere, and nothing else', () => {
  assert.deepStrictEqual(links('div', 'data-url', 'https://kde.org/x?y=1'), ['address:https://kde.org/x?y=1']);
  assert.deepStrictEqual(links('meta', 'content', 'https://kde.org'), ['address:https://kde.org']);
  for (const [e, n, v] of [['svg', 'xmlns', 'http://www.w3.org/2000/svg'], ['svg', 'xmlns:xlink', 'http://www.w3.org/1999/xlink'], ['a', 'href', ' javascript:void(0)'], ['a', 'href', ''],
    ['use', 'href', '#icon'], ['use', 'xlink:href', '#icon'], ['div', 'class', 'card hot'], ['div', 'title', 'see https://kde.org for more'], ['button', 'action', 'save'], ['div', 'data', 'x'], ['p', 'title', 'https://']])
    assert.deepStrictEqual(links(e, n, v), [], `${e} ${n}=${v}`);
});

test('nothing here that Qt’s JavaScript lacks', () => {
  assert.ok(!/\.(trimEnd|trimStart|replaceAll|at)\(/.test(src));
});
