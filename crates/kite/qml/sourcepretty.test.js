// Run with: node --test crates/kite/qml/sourcepretty.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const src = fs.readFileSync(__dirname + '/sourcepretty.js', 'utf8').replace('.pragma library', '');
const P = new Function(src + '\nreturn {looksMinified, script, sheet, markup, json, jsonCompact, jsonRead, jsonNumber, jsonWrite};')();

test('a minified script is laid out, blocks indented', () => {
  const out = P.script('function a(b){if(b){return 1}else{return 2}}var c=a(1);');
  assert.strictEqual(out, 'function a(b){\n  if(b){\n    return 1\n  }else{\n    return 2\n  }\n}\nvar c=a(1);');
});

test('strings, templates, regular expressions and comments are left as they are', () => {
  const s = 'var a="{;}",b=`x${{a:1}.a};y`,c=/[{}];/g,d=1/2;/* {;} */x()';
  const out = P.script(s);
  for (const part of ['"{;}"', '`x${{a:1}.a};y`', '/[{}];/g', '1/2', '/* {;} */'])
    assert.ok(out.includes(part), part + ' in:\n' + out);
});

test('a for loop keeps its semicolons on one line', () => {
  assert.strictEqual(P.script('for(var i=0;i<3;i++){f(i)}'), 'for(var i=0;i<3;i++){\n  f(i)\n}');
});

test('the script, laid out, still runs the same', () => {
  const s = 'var r=[];for(var i=0;i<3;i++){r.push(i*2)}if(r.length>2){r.push("{}")}else{r.push(0)}var t=`${r.join(",")}`;t';
  assert.strictEqual(eval(P.script(s)), eval(s));
});

test('a minified style sheet is laid out', () => {
  const out = P.sheet('a{color:red;background:url("x;{}.png")}@media (min-width:1px){b{margin:0}}');
  assert.strictEqual(out, 'a {\n  color: red;\n  background: url("x;{}.png")\n}\n@media (min-width:1px) {\n  b {\n    margin: 0\n  }\n}');
});

test('what looks minified', () => {
  assert.ok(P.looksMinified('x'.repeat(5000)));
  assert.ok(!P.looksMinified('a\n'.repeat(500)));
});

test('no string methods that Qt\'s JavaScript lacks', () => {
  const code = src.replace(/\/\/.*$/gm, '');
  assert.ok(!/\.(trimEnd|trimStart|replaceAll|at)\(/.test(code), 'uses one of trimEnd, trimStart, replaceAll, at');
});

test('markup is laid out an element a line, short text kept inline', () => {
  const out = P.markup('<!doctype html><html><head><meta charset="utf-8"><title>T</title></head><body><div class="a>b"><p>Hello <b>you</b></p><br><img src="x"></div></body></html>');
  assert.strictEqual(out, '<!doctype html>\n<html>\n  <head>\n    <meta charset="utf-8">\n    <title>T</title>\n  </head>\n  <body>\n    <div class="a>b">\n      <p>\n        Hello\n        <b>you</b>\n      </p>\n      <br>\n      <img src="x">\n    </div>\n  </body>\n</html>');
});

test('markup keeps what scripts hold, laid out, and pre as it came', () => {
  const out = P.markup('<div><script>if(a<b){f()}</script><pre>  x\n  y</pre></div>');
  assert.ok(out.includes('if(a<b){\n'), out);
  assert.ok(out.includes('<pre>  x\n  y</pre>'), out);
});

test('XML: no void elements, self-closing tags stay', () => {
  assert.strictEqual(P.markup('<?xml version="1.0"?><a><br><c/></br><!-- n --></a>', true),
    '<?xml version="1.0"?>\n<a>\n  <br>\n    <c/>\n  </br>\n  <!-- n -->\n</a>');
});

test('what a call holds is laid out as elsewhere, statement by statement', () => {
  const out = P.script('(()=>{"use strict";var e=1;for(var i=0;i<2;i++){e+=i}$(function(){a();b()})})()');
  assert.ok(out.includes('\n  "use strict";\n  var e=1;\n  for(var i=0;i<2;i++){\n'), out);
  assert.ok(out.includes('\n    a();\n    b()\n'), out);
});

test('templates in templates, and a regular expression after a condition', () => {
  const t = 'x=`a${`b  ${"}"}  c`}  d`;if(a)/x"y/.test(b);c=(a)/2;d="e"';
  const out = P.script(t);
  assert.ok(out.includes('`a${`b  ${"}"}  c`}  d`'), out);
  assert.ok(out.includes('/x"y/.test(b);\nc=(a)/2;\nd="e"'), out);
});

test('nested rules keep their selectors', () => {
  const out = P.sheet('@media (min-width:1px){a:hover{color:red;&:focus{top:0}}a::before{content:"{";left:1px}}');
  assert.ok(out.includes('  a:hover {\n    color: red;\n    &:focus {\n      top: 0\n'), out);
  assert.ok(out.includes('  a::before {\n    content: "{";\n    left: 1px\n'), out);
});

test('JSON is laid out by its text', () => {
  const text = '{"id":12345678901234567890,"2":1,"1":[],"v":1.0,"a":"x, {\\"y\\": 1}","a":{ }}';
  const out = P.json(text);
  assert.strictEqual(out, '{\n  "id": 12345678901234567890,\n  "2": 1,\n  "1": [],\n  "v": 1.0,\n  "a": "x, {\\"y\\": 1}",\n  "a": {}\n}');
  assert.strictEqual(P.jsonCompact(out), text.replace('{ }', '{}'));
  assert.strictEqual(P.json('{"a":1}\n{"a":2}\n'), '{\n  "a": 1\n}\n{\n  "a": 2\n}');
});

test('JSON read keeps the numbers a script cannot hold', () => {
  const v = P.jsonRead('{"id":12345678901234567890,"n":12,"s":"1.0"}');
  assert.strictEqual(P.jsonNumber(v.id), '12345678901234567890');
  assert.strictEqual(v.n, 12);
  assert.strictEqual(P.jsonNumber(v.s), null);
  assert.strictEqual(P.jsonWrite(v), '{\n  "id": 12345678901234567890,\n  "n": 12,\n  "s": "1.0"\n}');
});
