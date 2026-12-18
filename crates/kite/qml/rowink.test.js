// Run with: node --test crates/kite/qml/rowink.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const src = fs.readFileSync(__dirname + '/rowink.js', 'utf8').replace('.pragma library', '');
const R = new Function(src + '\nreturn {contrast, mix, under, ink, rowInk, pressedInk};')();

const rgb = (r, g, b) => ({ r: r / 255, g: g / 255, b: b / 255, a: 1 });
const same = (a, b) => assert.deepStrictEqual([a.r, a.g, a.b].map((v) => Math.round(v * 255)), [b.r, b.g, b.b].map((v) => Math.round(v * 255)));

// HelloLight: a dark blue selection, links in the same blue.
const hello = {
  backgroundColor: rgb(255, 255, 255), textColor: rgb(36, 36, 36), linkColor: rgb(49, 91, 239),
  highlightColor: rgb(49, 91, 239), highlightedTextColor: rgb(255, 255, 255),
};
// Breeze Light: a light blue selection.
const breeze = {
  backgroundColor: rgb(255, 255, 255), textColor: rgb(35, 38, 41), linkColor: rgb(41, 128, 185),
  highlightColor: rgb(61, 174, 233), highlightedTextColor: rgb(255, 255, 255),
};
// Breeze Dark.
const dark = {
  backgroundColor: rgb(20, 22, 24), textColor: rgb(252, 252, 252), linkColor: rgb(29, 153, 243),
  highlightColor: rgb(61, 174, 233), highlightedTextColor: rgb(252, 252, 252),
};

test('contrast is 21 for black on white and 1 for a colour on itself', () => {
  assert.ok(Math.abs(R.contrast(rgb(0, 0, 0), rgb(255, 255, 255)) - 21) < 0.01);
  assert.ok(Math.abs(R.contrast(hello.linkColor, hello.linkColor) - 1) < 1e-9);
});

test('a row neither chosen nor hovered keeps its colours', () => {
  for (const t of [hello, breeze, dark]) {
    same(R.rowInk(t, t.textColor, false, false), t.textColor);
    same(R.rowInk(t, t.linkColor, false, false), t.linkColor);
  }
});

test('a chosen row uses the text colour for selections', () => {
  for (const t of [hello, breeze, dark]) {
    same(R.rowInk(t, t.textColor, true, false), t.highlightedTextColor);
    same(R.rowInk(t, t.linkColor, true, false), t.highlightedTextColor);
  }
});

test('a hovered row: a link in the selection colour gives way to the text colour', () => {
  // On Hello's tint of that same blue the link no longer reads.
  same(R.rowInk(hello, hello.linkColor, false, true), hello.textColor);
  same(R.rowInk(hello, hello.textColor, false, true), hello.textColor);
});

test('on a hovered row, whatever is picked reads on the tint, where anything can', () => {
  const schemes = [hello, breeze, dark];
  for (const t of schemes) {
    const bg = R.under(t.backgroundColor, t.highlightColor, false, true);
    for (const wanted of [t.textColor, t.linkColor]) {
      const got = R.rowInk(t, wanted, false, true);
      const best = Math.max(R.contrast(t.textColor, bg), R.contrast(t.highlightedTextColor, bg), R.contrast(wanted, bg));
      assert.ok(R.contrast(got, bg) >= Math.min(4.5, best) - 1e-9, JSON.stringify(t.highlightColor));
    }
  }
});

test('the hover tint lies between the background and the selection colour', () => {
  const tint = R.under(hello.backgroundColor, hello.highlightColor, false, true);
  same(tint, R.mix(hello.backgroundColor, hello.highlightColor, 0.3));
  assert.ok(tint.b > hello.highlightColor.b && tint.r < 1);
});

test('a pressed button filled with a dark selection colour turns its icon to the colour for selections', () => {
  same(R.pressedInk(hello, hello.textColor, hello.highlightColor), hello.highlightedTextColor);
  // A lit icon (in the selection colour) as well.
  same(R.pressedInk(hello, hello.highlightColor, hello.highlightColor), hello.highlightedTextColor);
});

test("a pressed button with a light tint keeps its icon's colour", () => {
  const tint = R.mix(breeze.backgroundColor, breeze.highlightColor, 0.33);
  same(R.pressedInk(breeze, breeze.textColor, tint), breeze.textColor);
  const darkTint = R.mix(dark.backgroundColor, dark.highlightColor, 0.33);
  same(R.pressedInk(dark, dark.textColor, darkTint), dark.textColor);
});

test('graphics need less contrast than text', () => {
  // 3:1 is enough for an icon, not for text.
  const grey = rgb(148, 148, 148);
  assert.ok(R.contrast(grey, hello.backgroundColor) >= 3 && R.contrast(grey, hello.backgroundColor) < 4.5);
  same(R.pressedInk(hello, grey, hello.backgroundColor), grey);
  same(R.ink(grey, hello.backgroundColor, [hello.textColor]), hello.textColor);
});
