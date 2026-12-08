// Run with: node --test crates/kite/qml/sourcepretty.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const src = fs.readFileSync(__dirname + '/sourcepretty.js', 'utf8').replace('.pragma library', '');
const P = new Function(src + '\nreturn {looksMinified, script, sheet};')();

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
