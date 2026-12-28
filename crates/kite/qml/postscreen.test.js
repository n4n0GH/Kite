// Run with: node --test crates/kite/qml/postscreen.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const src = fs.readFileSync(__dirname + '/postscreen.js', 'utf8').replace('.pragma library', '');
const P = new Function(src + '\nreturn {stamp, duration, serverOf, classify, httpMayHelp, row, head, memoryLine, failedLoad, crashedTab, serial, help, command, plain, rich, gameStatus, tail, facts};')();

const text = (lines) => lines.map(P.plain).join('\n');

test('the logo in letters: the drawing, each run of letters with a colour of its own', () => {
  const logo = new Function(fs.readFileSync(__dirname + '/postlogo.js', 'utf8').replace('.pragma library', '') + '\nreturn {WIDTH, ROWS};')();
  assert.ok(logo.ROWS.length >= 30 && logo.WIDTH >= 60 && logo.WIDTH <= 80, logo.ROWS.length + ' rows of ' + logo.WIDTH);
  const colours = new Set();
  for (const row of logo.ROWS) {
    assert.ok(P.plain(row).length <= logo.WIDTH, P.plain(row));
    for (const [letters, colour] of row) {
      assert.ok(!/[^\x20-\x7e]/.test(letters), letters);
      // (Blanks may ride along with the letters before them; letters always have a colour.)
      if (colour === '') assert.strictEqual(letters.trim(), '', letters);
      else { assert.ok(/^#[0-9a-f]{3}$/.test(colour), colour); colours.add(colour); }
    }
  }
  assert.strictEqual(Math.max(...logo.ROWS.map((row) => P.plain(row).length)), logo.WIDTH);
  // As the icon is coloured: the globe's blues, the head's cream, the beak's yellow.
  const rgb = [...colours].map((c) => [1, 2, 3].map((i) => parseInt(c[i], 16)));
  assert.ok(rgb.some(([r, g, b]) => b > r + 3 && b >= 9), 'a blue');
  assert.ok(rgb.some(([r, g, b]) => r >= 14 && g >= 13 && b >= 11), 'a cream');
  assert.ok(rgb.some(([r, g, b]) => r >= 13 && g >= 10 && b <= 6), 'a yellow');
  // It is the user's drawing, letter for letter.
  // (Where the drawing is still beside the repository's other files: postlogo.py reads it there.)
  const drawing = __dirname + '/../../../kite_ascii_logo_uncolored.txt';
  if (fs.existsSync(drawing)) {
    const drawn = fs.readFileSync(drawing, 'utf8').replace(/\s+$/, '').split('\n');
    assert.deepStrictEqual(logo.ROWS.map((row) => P.plain(row).trimEnd()), drawn.map((line) => line.trimEnd()));
  }
  // And every colour is one that reads on black.
  for (const [r, g, b] of rgb) assert.ok(Math.max(r, g, b) >= 8, [r, g, b].join());
});

test('the rows as facts, for the report that copying gives', () => {
  const at = new Date(2026, 11, 20, 13, 5, 9);
  const load = P.facts(P.failedLoad({ url: 'https://a.example/x', reason: 'tcp connect error: Connection refused (os error 111)', code: 0, waitedMs: 400, at, proxy: 'None', engine: 'kweb' }));
  assert.deepStrictEqual(load.map((f) => f[0]), ['Server', 'Connection', 'Waited', 'Proxy', 'kweb says', 'Time']);
  assert.strictEqual(load[0][1], 'a.example, port 443');
  const crash = P.facts(P.crashedTab({ url: 'https://a.example/', title: 'A', engine: 'kweb', reason: 'index out of bounds (dom/x.rs:3:9)', how: '', livedMs: 1000, at, kiteKb: 5, report: '' }));
  assert.ok(crash.some(([label, value]) => label === 'Cause' && value === 'index out of bounds') && crash.some(([label, value]) => label === 'At' && value === 'dom/x.rs:3:9'), JSON.stringify(crash));
  assert.strictEqual(P.command('copy').action, 'copy');
  assert.strictEqual(P.command('Copy screen').action, 'copyscreen');
});

test('when http may help where https failed', () => {
  // A server without https: nothing listens there, the packets go nowhere, or it is no TLS.
  assert.ok(P.httpMayHelp('HTTP failure: client error (Connect): tcp connect error to 127.0.0.1:443: Connection refused (os error 111)', 0));
  assert.ok(P.httpMayHelp('HTTP failure: client error (Connect): tcp connect error to 127.0.0.1:443: deadline has elapsed', 0));
  assert.ok(P.httpMayHelp('ERR_CONNECTION_REFUSED', -102));
  assert.ok(P.httpMayHelp('ERR_SSL_PROTOCOL_ERROR', -107));
  assert.ok(P.httpMayHelp('ERR_CONNECTION_RESET', -101));
  // A firewall's word for one port, and a proxy that couldn't get there.
  assert.ok(P.httpMayHelp('HTTP failure: client error (Connect): tcp connect error to 10.0.0.1:443: No route to host (os error 113)', 0));
  assert.ok(P.httpMayHelp('ERR_ADDRESS_UNREACHABLE', -109));
  assert.ok(P.httpMayHelp('HTTP failure: client error (Connect): tunnel error: unsuccessful', 0));
  assert.ok(P.httpMayHelp('net::ERR_TUNNEL_CONNECTION_FAILED', -111));
  // Its https sends back to http, which HTTPS-only makes https of.
  assert.ok(P.httpMayHelp('ERR_TOO_MANY_REDIRECTS', -310));
  assert.ok(P.httpMayHelp('Too many redirects', 0));
  // The server's own answer; no proxy; blocked.
  assert.ok(!P.httpMayHelp('', 404));
  assert.ok(!P.httpMayHelp('ERR_PROXY_CONNECTION_FAILED', -130));
  assert.ok(!P.httpMayHelp('ERR_BLOCKED_BY_CLIENT', -20));
  assert.ok(!P.httpMayHelp('HTTP failure: client error (Connect): tcp connect error: Network is unreachable (os error 101)', 0));
  // No such name, no network, or called off.
  assert.ok(!P.httpMayHelp('HTTP failure: client error (Connect): dns error: failed to lookup address information: Name or service not known', 0));
  assert.ok(!P.httpMayHelp('ERR_INTERNET_DISCONNECTED', -106));
  assert.ok(!P.httpMayHelp('ERR_ABORTED', -3));
});

test('what kind of failure the engines\' words tell of', () => {
  const kind = (reason, code) => P.classify(reason, code).kind;
  // kweb (the network library's words, as servo-net passes them on).
  assert.strictEqual(kind('HTTP failure: client error (Connect): tcp connect error to 127.0.0.1:8791: deadline has elapsed'), 'timeout');
  assert.strictEqual(kind('HTTP failure: client error (Connect): tcp connect error to 127.0.0.1:8793: Connection refused (os error 111)'), 'refused');
  assert.strictEqual(kind('HTTP failure: client error (Connect): dns error: failed to lookup address information: Name or service not known'), 'dns');
  assert.strictEqual(kind('HTTP failure: client error (Connect): tcp connect error to 10.0.0.1:80: Network is unreachable (os error 101)'), 'unreachable');
  assert.strictEqual(kind('HTTP failure: client error (SendRequest): connection closed before message completed'), 'closed');
  assert.strictEqual(kind('HTTP failure: client error (Connect): received corrupt message of type InvalidContentType'), 'secure');
  assert.strictEqual(kind('Request attempted on bad port'), 'port');
  assert.strictEqual(kind('Too many redirects'), 'redirects');
  assert.strictEqual(kind('Unsupported scheme'), 'scheme');
  assert.strictEqual(kind('Decompression error'), 'answer');
  assert.strictEqual(kind('Request failed'), 'other');
  // QtWebEngine (Chromium's names and numbers).
  assert.strictEqual(kind('ERR_CONNECTION_TIMED_OUT', -118), 'timeout');
  assert.strictEqual(kind('ERR_TIMED_OUT', -7), 'timeout');
  assert.strictEqual(kind('ERR_NAME_NOT_RESOLVED', -105), 'dns');
  assert.strictEqual(kind('ERR_CONNECTION_REFUSED', -102), 'refused');
  assert.strictEqual(kind('ERR_INTERNET_DISCONNECTED', -106), 'unreachable');
  assert.strictEqual(kind('ERR_CONNECTION_RESET', -101), 'closed');
  assert.strictEqual(kind('ERR_EMPTY_RESPONSE', -324), 'closed');
  assert.strictEqual(kind('ERR_UNSAFE_PORT', -312), 'port');
  assert.strictEqual(kind('ERR_TOO_MANY_REDIRECTS', -310), 'redirects');
  assert.strictEqual(kind('ERR_SSL_PROTOCOL_ERROR', -107), 'secure');
  assert.strictEqual(kind('ERR_PROXY_CONNECTION_FAILED', -130), 'proxy');
  assert.strictEqual(kind('', 0), 'other');
  assert.strictEqual(kind(undefined, undefined), 'other');
});

test('the server of an address', () => {
  assert.deepStrictEqual(P.serverOf('https://example.org/a?b#c'), { scheme: 'https', host: 'example.org', port: 443 });
  assert.deepStrictEqual(P.serverOf('http://user:pw@127.0.0.1:8791/x'), { scheme: 'http', host: '127.0.0.1', port: 8791 });
  assert.deepStrictEqual(P.serverOf('http://[::1]:8080/'), { scheme: 'http', host: '[::1]', port: 8080 });
  assert.deepStrictEqual(P.serverOf('about:blank'), { scheme: '', host: '', port: 0 });
});

test('lengths of time, and the time of day', () => {
  assert.strictEqual(P.duration(0), '0.0 s');
  assert.strictEqual(P.duration(15020), '15.0 s');
  assert.strictEqual(P.duration(200000), '3 min 20 s');
  assert.strictEqual(P.duration(7500000), '2 h 5 min');
  assert.strictEqual(P.duration(-1), '');
  assert.strictEqual(P.stamp(new Date(2026, 11, 11, 9, 5, 2)), '2026-12-11 09:05:02');
});

test('a page that timed out', () => {
  const lines = P.failedLoad({ url: 'http://slow.example:8791/x', reason: 'HTTP failure: client error (Connect): tcp connect error to 203.0.113.9:8791: deadline has elapsed', code: 0, waitedMs: 15012, at: new Date(2026, 11, 11, 13, 30, 2), proxy: 'None', engine: 'kweb' });
  const t = text(lines);
  assert.ok(t.includes('Loading http://slow.example:8791/x'), t);
  assert.ok(/Server \.+ slow\.example, port 8791/.test(t), t);
  assert.ok(/Tried \.+ 203\.0\.113\.9:8791/.test(t), t);
  assert.ok(/Connection \.+ No answer \(connection timed out\)/.test(t), t);
  assert.ok(/Waited \.+ 15\.0 s/.test(t), t);
  assert.ok(/Proxy \.+ None/.test(t), t);
  assert.ok(/kweb says \.+ HTTP failure: client error/.test(t), t);
  assert.ok(/Time \.+ 2026-12-11 13:30:02/.test(t), t);
  assert.ok(t.endsWith('PAGE LOAD FAILURE, TYPE RETRY AND PRESS ENTER'), t);
  // The rows' values start in one column.
  const starts = lines.filter((l) => l.length === 2 && l[0][0].startsWith('  ')).map((l) => l[0][0].length);
  assert.ok(starts.length >= 6 && starts.every((s) => s === starts[0]), String(starts));
  // What failed is in the tone for it.
  assert.ok(lines.some((l) => l.length === 2 && l[1][1] === 'bad'));
});

test('a page of QtWebEngine\'s, with Chromium\'s number; an address that is the server', () => {
  const t = text(P.failedLoad({ url: 'https://nowhere.invalid/', reason: 'ERR_NAME_NOT_RESOLVED', code: -105, waitedMs: 40, at: new Date(0), proxy: 'SOCKS5 127.0.0.1:9050', engine: 'Chromium' }));
  assert.ok(/Name lookup \.+ Not found/.test(t), t);
  assert.ok(/Chromium says \.+ ERR_NAME_NOT_RESOLVED \(-105\)/.test(t), t);
  assert.ok(/Proxy \.+ SOCKS5 127\.0\.0\.1:9050/.test(t), t);
  assert.ok(!t.includes('Tried'), t);
  // (The address tried is not said twice when the address names it.)
  const same = text(P.failedLoad({ url: 'http://127.0.0.1:8793/', reason: 'HTTP failure: client error (Connect): tcp connect error to 127.0.0.1:8793: Connection refused (os error 111)', at: new Date(0), engine: 'kweb' }));
  assert.ok(!same.includes('Tried') && /Connection \.+ Refused by the server/.test(same), same);
});

test('a crashed tab of kweb, and one of QtWebEngine', () => {
  const k = text(P.crashedTab({ url: 'https://example.org/', title: 'Example', engine: 'kweb engine on Servo 0.8.0', reason: 'called `Option::unwrap()` on a `None` value (servo-script/fetch/body.rs:612:38)', how: '', livedMs: 724000, at: new Date(2026, 11, 11, 13, 30, 2), kiteKb: 1204224, report: '/home/u/.local/share/kite/logs/default/crash.txt' }));
  assert.ok(/Page thread \.+ Halted/.test(k), k);
  assert.ok(/Cause \.+ called `Option::unwrap\(\)` on a `None` value\n/.test(k), k);
  assert.ok(/At \.+ servo-script\/fetch\/body\.rs:612:38/.test(k), k);
  assert.ok(/Page lived \.+ 12 min 4 s/.test(k), k);
  assert.ok(/Kite's memory \.+ 1204224K/.test(k), k);
  assert.ok(/Report \.+ \/home\/u\/\.local\/share\/kite\/logs\/default\/crash\.txt/.test(k), k);
  assert.ok(/Title \.+ Example/.test(k), k);
  assert.ok(k.endsWith('TAB HALTED, TYPE RETRY AND PRESS ENTER'), k);
  const q = text(P.crashedTab({ url: 'https://example.org/', title: 'https://example.org/', engine: 'QtWebEngine 6.14.0', reason: 'exit code 11', how: 'crashed', livedMs: -1, at: new Date(0), kiteKb: 0, report: '' }));
  assert.ok(/Page process \.+ Crashed \(exit code 11\)/.test(q), q);
  assert.ok(!q.includes('Title') && !q.includes('Page lived') && !q.includes('Report') && !q.includes('memory'), q);
  // A reason without a place, and none at all.
  assert.ok(/Cause \.+ kweb could not make a surface to paint on/.test(text(P.crashedTab({ url: 'x', engine: 'kweb', reason: 'kweb could not make a surface to paint on', at: new Date(0) }))));
  assert.ok(!text(P.crashedTab({ url: 'x', engine: 'kweb', reason: '', at: new Date(0) })).includes('Cause'));
});

test('the words the prompt knows', () => {
  for (const w of ['retry', 'RETRY', ' Reload ', 'r', 'again']) assert.strictEqual(P.command(w).action, 'retry', w);
  assert.strictEqual(P.command('back').action, 'back');
  assert.deepStrictEqual(P.command('GO  example.org/a  b'), { action: 'go', arg: 'example.org/a b', lines: [] });
  assert.strictEqual(P.command('go').action, '');
  assert.ok(text(P.command('go').lines).includes('GO where?'));
  assert.strictEqual(P.command('close').action, 'close');
  assert.strictEqual(P.command('copy').action, 'copy');
  assert.strictEqual(P.command('report').action, 'report');
  assert.strictEqual(P.command('setup').action, 'setup');
  assert.strictEqual(P.command('cls').action, 'clear');
  assert.strictEqual(P.command('ver').action, 'ver');
  for (const w of ['zork', 'ZORK', 'zork1', 'play', 'play zork', 'play zork 1', 'play Zork I']) assert.strictEqual(P.command(w).action, 'game', w);
  assert.strictEqual(P.command('play chess').action, '');
  assert.strictEqual(P.command('license').action, 'license');
  assert.strictEqual(P.command('LICENCE').action, 'license');
  assert.deepStrictEqual(P.command('   '), { action: '', lines: [] });
  assert.ok(text(P.command('help').lines).includes('RETRY') && text(P.command('?').lines).includes('GO <address>'));
  // The game is not in the list: it is for those who try.
  assert.ok(!/zork/i.test(text(P.command('help').lines)));
  assert.strictEqual(text(P.command('xyzzy').lines), 'A hollow voice says "Fool."');
  assert.strictEqual(text(P.command('Frobnicate now').lines), 'I don\'t know the word "frobnicate". Type HELP for the words I know.');
});

test('every word in the help is one the prompt knows', () => {
  for (const line of P.help().slice(1)) {
    const word = line[0][0].trim().split(' ')[0];
    const c = P.command(word + (line[0][0].includes('<') ? ' x' : ''));
    assert.ok(c.action !== '' || c.lines.length === 0, word);
    assert.ok(!text(c.lines).includes("don't know"), word);
  }
});

test('the head and the line at the very bottom', () => {
  const info = { version: '1.0.5', engine: 'kweb engine on Servo 0.8.0, SpiderMonkey 140.5', engineVersion: '0.8.0', cpu: 'AMD Ryzen 7 5800X 8-Core Processor at 3800MHz', memoryKb: 32768000 };
  const head = P.head(info, 2026).concat([P.memoryLine(1234.5, info.memoryKb)]);
  assert.ok(text(head).includes('Kite Modular Browser v1.0.5') && text(head).includes('Copyright (C) 2026, Kite'));
  assert.ok(text(P.head(info, 2028)).includes('Copyright (C) 2026-28, Kite'));
  assert.ok(text(head).endsWith('Memory Test :     1234K'), text(head));
  assert.strictEqual(P.plain(P.memoryLine(32768000, 32768000)), 'Memory Test : 32768000K OK');
  assert.strictEqual(P.serial(info, new Date(2026, 11, 11)), '12/11/2026-KWEB-0.8.0-KITE105-00');
  assert.strictEqual(P.serial({ version: '1.0.5', engine: 'QtWebEngine 6.14.0 (Chromium 140.0)', engineVersion: '6.14.0' }, new Date(2026, 0, 2)), '01/02/2026-QTWEBENGINE-6.14.0-KITE105-00');
});

test('rich text keeps what a page could have put in an address or a title as text', () => {
  const html = P.rich([[['<b>&"x"</b>', 'hi'], [' plain <i>', '']]], { hi: '#fff' });
  assert.strictEqual(html, '<span style="color:#fff">&lt;b&gt;&amp;"x"&lt;/b&gt;</span> plain &lt;i&gt;');
  // (A colour by itself, as the logo's letters have; a tone nobody knows is none.)
  assert.strictEqual(P.rich([[['88', '#fed'], ['x', 'nosuch']]], {}), '<span style="color:#fed">88</span>x');
  const lines = P.failedLoad({ url: 'http://x.example/<img src=x onerror=alert(1)>', reason: '<script>', at: new Date(0), engine: 'kweb' });
  assert.ok(!/<(img|script)/.test(P.rich(lines, { bad: 'red', hi: 'white' })));
});

test('the game\'s status line and its text\'s end', () => {
  const s = P.gameStatus({ place: 'West of House', first: 0, second: 3, time: false }, 60);
  assert.strictEqual(s.length, 60);
  assert.ok(s.startsWith(' West of House ') && s.endsWith('Score: 0  Moves: 3 '), s);
  assert.ok(P.gameStatus({ place: 'Deck', first: 9, second: 5, time: true }, 40).endsWith('Time: 9:05 '));
  assert.strictEqual(P.gameStatus(null, 60), '');
  assert.strictEqual(P.tail('short', 100), 'short');
  assert.strictEqual(P.tail('one\ntwo\nthree\nfour', 11), 'three\nfour');
  assert.strictEqual(P.tail('one\ntwo\nthree\nfour', 6), 'four');
});
