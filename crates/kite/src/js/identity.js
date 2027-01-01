// Pages told the same story as their server, when Kite sends another browser's
// user agent: Google's sign-in (Settings → Privacy, "Sign in to Google") and
// sites given one of their own (Site Settings). The headers lose Chromium's
// client hints then (glue.cpp), so the pages lose navigator.userAgentData.
// And when it sends QtWebEngine's own, which Kite's leaves out, as to YouTube.
(() => {
  // Whose pages, if not all it is put into: YOUTUBE, or SIGN_IN for Google's.
  const only = __KITE_ONLY__;
  if (only === 'YOUTUBE') {
    // (And what is in frames of those. An empty frame has the origin of who made it.)
    const host = origin => /^https?:\/\/([^:/]+)/.exec(origin)?.[1] ?? '';
    const isOne = origin => host(origin) !== 'accounts.youtube.com' && /(^|\.)(youtube\.com|youtube-nocookie\.com|youtu\.be)$/.test(host(origin));
    if (host(self.origin) === 'accounts.youtube.com' || ![self.origin, ...location.ancestorOrigins].some(isOne)) return;
  }
  // (Not in other sites' pages, as with the headers: ffi.rs, user_agent_for.)
  if (only === 'SIGN_IN' && ![...location.ancestorOrigins].every(o => /^https?:\/\/([^/]+\.)?google\.com(:\d+)?$/.test(o))) return;
  const set = (name, value) => Object.defineProperty(Navigator.prototype, name, { get() { return value; }, configurable: true, enumerable: true });
  const ua = __KITE_UA__;
  const gecko = /\bGecko\/\d/.test(ua) && !/like Gecko/.test(ua);
  const apple = /AppleWebKit\//.test(ua) && !/Chrome\/|Chromium\//.test(ua);
  set('userAgent', ua);
  if (/\bQtWebEngine\//.test(ua)) return set('appVersion', ua.replace(/^Mozilla\//, ''));
  // Firefox gives "5.0 (X11)", the others the user agent from after "Mozilla/".
  set('appVersion', gecko ? ua.slice(ua.indexOf('(')).replace(/^\(([^;)]*)[;)].*/, '5.0 ($1)').replace(/ NT [\d.]+/, '') : ua.replace(/^Mozilla\//, ''));
  set('vendor', gecko ? '' : apple ? 'Apple Computer, Inc.' : 'Google Inc.');
  const platform = /iPhone/.test(ua) ? 'iPhone' : /iPad/.test(ua) ? 'iPad' : /Android/.test(ua) ? 'Linux armv81'
    : /Windows/.test(ua) ? 'Win32' : /Macintosh/.test(ua) ? 'MacIntel' : /Linux/.test(ua) ? 'Linux x86_64' : null;
  if (platform) set('platform', platform);
  delete Navigator.prototype.userAgentData;
})();
