'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const src = fs.readFileSync(path.join(__dirname, 'ytdl.js'), 'utf8').replace('.pragma library', '');
const Y = new Function(src + '\nreturn {videoUrl, titleOf, QUALITIES, idOf, nameOf, mimeOf, worthAnotherTry, plainly};')();
const plugin = JSON.parse(fs.readFileSync(path.join(__dirname, 'plugin.json'), 'utf8'));

test('video pages, and only those', () => {
  const v = 'https://www.youtube.com/watch?v=dQw4w9WgXcQ';
  assert.strictEqual(Y.videoUrl('https://www.youtube.com/watch?v=dQw4w9WgXcQ'), v);
  assert.strictEqual(Y.videoUrl('https://www.youtube.com/watch?list=PL123&v=dQw4w9WgXcQ&index=2'), v);
  assert.strictEqual(Y.videoUrl('https://m.youtube.com/watch?v=dQw4w9WgXcQ&t=42s'), v);
  assert.strictEqual(Y.videoUrl('https://music.youtube.com/watch?v=dQw4w9WgXcQ'), v);
  assert.strictEqual(Y.videoUrl('https://youtube.com/shorts/dQw4w9WgXcQ'), v);
  assert.strictEqual(Y.videoUrl('https://www.youtube.com/live/dQw4w9WgXcQ?si=x'), v);
  assert.strictEqual(Y.videoUrl('https://youtu.be/dQw4w9WgXcQ?t=1'), v);
  for (const no of ['https://www.youtube.com/', 'https://www.youtube.com/@someone', 'https://www.youtube.com/results?search_query=v%3D',
    'https://www.youtube.com/watch?v=short', 'https://www.youtube.com/watch?v=dQw4w9WgXcQx', 'https://notyoutube.com/watch?v=dQw4w9WgXcQ',
    'https://www.youtube.com.evil.example/watch?v=dQw4w9WgXcQ', 'https://evil.example/?u=https://youtu.be/dQw4w9WgXcQ', 'kite:start', '']) {
    assert.strictEqual(Y.videoUrl(no), '', no);
  }
});

// (The same as in ytdlp.rs: what the button asks for and what the runner answers to must be one address.)
test('posts on X, and only those', () => {
  const v = 'https://x.com/i/status/1790637656616943991';
  for (const yes of ['https://x.com/historyinmemes/status/1790637656616943991', 'https://twitter.com/historyinmemes/status/1790637656616943991?s=20',
    'https://mobile.twitter.com/historyinmemes/status/1790637656616943991/', 'https://www.x.com/i/status/1790637656616943991#top',
    'https://x.com/i/web/status/1790637656616943991', 'https://x.com/historyinmemes/status/1790637656616943991/photo/1']) {
    assert.strictEqual(Y.videoUrl(yes), v, yes);
  }
  assert.strictEqual(Y.videoUrl('https://x.com/a/status/20/video/2'), 'https://x.com/i/status/20/video/2');
  for (const no of ['https://x.com/', 'https://x.com/home', 'https://x.com/historyinmemes', 'https://x.com/a/status/', 'https://x.com/a/status/12ab',
    'https://x.com/a/status/020', 'https://x.com/a/status/12345678901234567890', 'https://x.com//status/20', 'https://x.com/a/likes/20',
    'https://notx.com/a/status/20', 'https://x.com.evil.example/a/status/20', 'https://evil.example/?u=https://x.com/a/status/20',
    'https://x.com@evil.example/a/status/20', 'https://x.com:8443/a/status/20', 'https://x.com/a/status/$(id)']) {
    assert.strictEqual(Y.videoUrl(no), '', no);
  }
});

test('the video name from the tab title', () => {
  assert.strictEqual(Y.titleOf('Historic Vids on X: "One of the most intense moments in history" / X'), 'Historic Vids: One of the most intense moments in history');
  assert.strictEqual(Y.titleOf('(2) Der auf X auf X: „Ein Film https://t.co/aB3 https://t.co/x9“ / X'), 'Der auf X: Ein Film');
  assert.strictEqual(Y.titleOf('jack on X: "https://t.co/aB3" / X'), 'jack');
  assert.strictEqual(Y.titleOf('X'), '');
  assert.strictEqual(Y.titleOf('Generation X'), 'Generation X');
  assert.strictEqual(Y.titleOf('(3) Some Video - YouTube'), 'Some Video');
  assert.strictEqual(Y.titleOf('Some - Video - YouTube'), 'Some - Video');
  assert.strictEqual(Y.titleOf(undefined), '');
});

test('a file known again by its video, and its type', () => {
  assert.strictEqual(Y.idOf('/v/Ultima - Test #2 [1577719236201414657].mp4'), '1577719236201414657');
  assert.strictEqual(Y.idOf('/v/[HD] A film [a-Z_9].f1 [aqz-KE-bpKQ].webm'), 'aqz-KE-bpKQ');
  assert.strictEqual(Y.idOf('/v/film.mp4'), '/v/film.mp4');
  assert.strictEqual(Y.nameOf('/v/[HD] A film [aqz-KE-bpKQ].webm'), '[HD] A film');
  assert.strictEqual(Y.mimeOf('/v/a [b].webm'), 'video/webm');
  assert.strictEqual(Y.mimeOf('/v/a [b].opus'), 'audio/ogg');
  assert.strictEqual(Y.mimeOf('/v/a [b].xyz'), 'video/mp4');
});

test('only a lost connection is worth another try by itself', () => {
  for (const yes of ['Unable to download webpage: The read operation timed out', "Unable to download JSON metadata: [Errno -3] Temporary failure in name resolution",
    'unable to download video data: HTTP Error 503: Service Unavailable', '[Errno 101] Network is unreachable', "('Connection aborted.', RemoteDisconnected('x'))", '1024 bytes read, 2048 more expected']) {
    assert.ok(Y.worthAnotherTry(yes), yes);
  }
  for (const no of ["There's no video in this post.", 'Video unavailable', 'unable to download video data: HTTP Error 403: Forbidden', "yt-dlp stopped with code 1.", 'Private video. Sign in if you\'ve been granted access to this video']) {
    assert.ok(!Y.worthAnotherTry(no), no);
    assert.strictEqual(Y.plainly(no), no);
  }
  assert.strictEqual(Y.plainly('unable to download video data: [Errno 101] Network is unreachable'), 'The connection was lost.');
  assert.strictEqual(Y.plainly('unable to download video data: HTTP Error 503: Service Unavailable'), "The site couldn't send it just now (error 503).");
});

test('the qualities in the manifest', () => {
  assert.ok(Y.QUALITIES.some((q) => q.k === plugin.settings.quality));
});
