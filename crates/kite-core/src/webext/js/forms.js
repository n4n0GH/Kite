// Logins and form autofill, in the isolated bridge world: the top frame's
// (bridge.js) and every other frame's (frame_transport.js). What they talk to,
// `k`, is the same to them.

// A listener costs a page each time it sends itself an event, and web apps (and
// the tests and benchmarks of them) send themselves clicks, inputs and keys by
// the ten thousand. So the listeners below wait for somebody to have to do with
// the document: whatever a person does to a form starts with focus moving into
// the document or with a pointer pressed on it, and neither is something pages
// make up in numbers. `whenUsed(fn)` runs `fn` then, in time for it to hear
// that very event (it listens on the document, which events reach after the
// window).
const whenUsed = (() => {
  let used = false, watching = false;
  const waiting = [];
  const first = (e) => {
    if (!e.isTrusted) return;
    used = true;
    for (const type of ['focusin', 'pointerdown']) window.removeEventListener(type, first, true);
    for (const fn of waiting.splice(0)) fn();
  };
  return (fn) => {
    if (used) { fn(); return; }
    waiting.push(fn);
    if (watching) return;
    watching = true;
    for (const type of ['focusin', 'pointerdown']) window.addEventListener(type, first, true);
  };
})();

// ---------------------------------------------------------------------------
// Password manager: login form detection and autofill (Falkon's AutoFill
// form observer). Runs in the bridge world, invisible to the page.
(function () {
  'use strict';
  if (globalThis.__kiteForms) return;
  Object.defineProperty(globalThis, '__kiteForms', { value: true });
  let kite = null;
  const queue = [];
  const withKite = (fn) => (kite ? fn(kite) : queue.push(fn));
  globalThis.__kiteFormsReady = (k) => { kite = k; for (const fn of queue.splice(0)) fn(k); k.fillLogin.connect((json) => fill(JSON.parse(json))); };

  const textTypes = new Set(['text', 'email', 'tel', '']);
  const visible = (el) => !!(el.offsetWidth || el.offsetHeight || el.getClientRects().length) && getComputedStyle(el).visibility !== 'hidden';
  const inputsOf = (root) => Array.from(root.querySelectorAll('input')).filter((i) => !i.disabled && (textTypes.has(i.type.toLowerCase()) || i.type.toLowerCase() === 'password'));

  function findUsername(inputs, pw) {
    const before = inputs.slice(0, inputs.indexOf(pw)).filter((i) => i.type.toLowerCase() !== 'password');
    const byAc = inputs.find((i) => /username|email/.test(i.autocomplete || ''));
    if (byAc) return byAc;
    const named = before.reverse().find((i) => /user|name|login|mail|account|id/i.test(i.name + ' ' + i.id) && visible(i));
    return named || before.find((i) => visible(i)) || before[0] || null;
  }

  function scopeOf(pw) { return pw.form || pw.closest('[role=form], form, dialog') || document; }

  // Which of the passwords in a form is the one to log in with from now on, and which it
  // takes the place of, if the form changes it. As in Firefox: by what the fields say they
  // are, else by which two are the same (the new one and its repeat).
  function passwordsIn(scope) {
    const filled = inputsOf(scope).filter((i) => i.type.toLowerCase() === 'password' && i.value && !/one-time-code/.test(i.autocomplete || ''));
    const said = (what) => filled.find((i) => (i.autocomplete || '').split(/\s+/).includes(what));
    const [a, b, c] = filled;
    const is = said('new-password');
    if (is) return { now: is, was: said('current-password') || filled.find((i) => i.value !== is.value && filled.indexOf(i) < filled.indexOf(is)) };
    if (filled.length < 2) return { now: a };
    if (filled.length === 2) return a.value === b.value ? { now: a } : { now: b, was: a };
    if (a.value === b.value) return { now: a, was: c.value !== a.value ? c : undefined };
    if (b.value === c.value) return { now: b, was: a };
    // (No telling which it is.)
    return a.value === c.value ? { now: a, was: b } : {};
  }

  function collect(pw, was) {
    const inputs = inputsOf(scopeOf(pw));
    const user = findUsername(inputs, pw);
    let data = '';
    for (const i of inputs) if (i.name) data += encodeURIComponent(i.name) + '=' + encodeURIComponent(i.value) + '&';
    return { username: user ? user.value : '', password: pw.value, was: was ? was.value : '', data };
  }

  let lastSent = '';
  function submitted(scope) {
    const { now, was } = passwordsIn(scope);
    if (!now) return;
    const d = collect(now, was);
    const key = d.username + '\u0000' + d.password;
    if (key === lastSent) return;
    lastSent = key;
    withKite((k) => k.formSubmitted(JSON.stringify(d)));
  }
  // Only what the user did (trusted events): a page's own synthetic clicks
  // and keys aren't logins.
  whenUsed(() => {
    document.addEventListener('submit', (e) => { if (e.isTrusted) submitted(e.target); }, true);
    // Script-driven logins: submit-like button clicks and Enter in a password field.
    document.addEventListener('click', (e) => {
      if (!e.isTrusted) return;
      const b = e.target && e.target.closest && e.target.closest('button, input[type=submit], input[type=button], [role=button]');
      if (b) submitted(scopeOf(b));
    }, true);
    document.addEventListener('keydown', (e) => { if (e.isTrusted && e.key === 'Enter' && e.target && e.target.type === 'password') submitted(scopeOf(e.target)); }, true);
  });

  // Setting values the way a user would, so frameworks (React, Vue) notice.
  function setValue(input, value) {
    const proto = Object.getPrototypeOf(input);
    const setter = Object.getOwnPropertyDescriptor(proto, 'value') || Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value');
    input.focus();
    setter.set.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
    input.blur();
  }

  function fill(cred) {
    // Only a login meant for this very page: the browser says whose it is, as it may
    // have been looked up for the page the tab is on its way to.
    if (!cred || cred.origin !== location.origin) return;
    const pws = inputsOf(document).filter((i) => i.type.toLowerCase() === 'password' && visible(i));
    const pw = pws[0] || inputsOf(document).find((i) => i.type.toLowerCase() === 'password');
    // First: restore named fields from the saved form data (Falkon behaviour).
    const byName = new Map();
    for (const pair of (cred.data || '').split('&')) {
      const [k, v] = pair.split('=');
      if (k && v !== undefined) try { byName.set(decodeURIComponent(k), decodeURIComponent(v)); } catch (e) {}
    }
    let filled = false;
    for (const i of inputsOf(document)) {
      if (i.name && byName.has(i.name) && i.type.toLowerCase() !== 'password') { setValue(i, byName.get(i.name)); filled = true; }
    }
    if (pw) {
      const user = findUsername(inputsOf(scopeOf(pw)), pw);
      if (user && cred.username && (!filled || !user.value)) setValue(user, cred.username);
      for (const p of pws.length ? pws.slice(0, 1) : [pw]) setValue(p, cred.password);
    } else {
      // Two-step logins (username first, password on the next screen).
      const u = inputsOf(document).find((i) => /username|email/.test(i.autocomplete || '') || i.type === 'email');
      if (u && cred.username) setValue(u, cred.username);
    }
  }

  // For kweb, where no login comes to this script (kweb_forms.js): which fields `fill` would
  // write into, and what for. `at` is a field's place among the document's.
  globalThis.__kiteLoginPlan = () => {
    const every = Array.from(document.querySelectorAll('input, select, textarea'));
    const field = (el, use) => ({ use, at: every.indexOf(el), name: el.name, id: el.id, empty: !el.value });
    const inputs = inputsOf(document);
    const plan = inputs.filter((i) => i.name && i.type.toLowerCase() !== 'password').map((i) => field(i, 'named'));
    const pws = inputs.filter((i) => i.type.toLowerCase() === 'password');
    const pw = pws.find(visible) || pws[0];
    const user = pw ? findUsername(inputsOf(scopeOf(pw)), pw) : inputs.find((i) => /username|email/.test(i.autocomplete || '') || i.type === 'email');
    if (user) plan.push(field(user, 'username'));
    if (pw) plan.push(field(pw, 'password'));
    return JSON.stringify(plan);
  };

  // Tell the browser when a login form is present (to autofill and show the key icon).
  let announced = false;
  function scan() {
    if (announced) return;
    const pw = inputsOf(document).find((i) => i.type.toLowerCase() === 'password' && visible(i) && i.autocomplete !== 'new-password');
    const two = !pw && inputsOf(document).find((i) => /username|webauthn/.test(i.autocomplete || '') && visible(i));
    if (!pw && !two) return;
    announced = true;
    withKite((k) => k.loginFormFound(!!pw && !pw.value));
  }
  // The form may come after the page has loaded: apps build themselves, and bring
  // their login up when asked. Watching every change of the document for it costs
  // a page that changes a lot, so it's looked for at times instead: ever less
  // often for half a minute after loading, and after whatever the user does,
  // which is what brings a form up later on.
  let wait = 150, waited = 0;
  function later() {
    if (announced || waited > 30000) return;
    setTimeout(() => { scan(); later(); }, wait);
    waited += wait;
    wait *= 1.4;
  }
  const start = () => { scan(); later(); };
  // (A document that was kept for Back and is shown again: told anew, kweb_forms.js.)
  globalThis.__kiteLoginAgain = () => { announced = false; scan(); };
  document.readyState === 'loading' ? document.addEventListener('DOMContentLoaded', start, { once: true }) : start();
  let looking = false;
  const lookSoon = (e) => {
    if (announced || looking || !e.isTrusted) return;
    looking = true;
    setTimeout(scan, 150);
    setTimeout(() => { looking = false; scan(); }, 1000);
  };
  whenUsed(() => { for (const type of ['focusin', 'pointerdown']) document.addEventListener(type, lookSoon, true); });
})();

// ---------------------------------------------------------------------------
// Form autofill (saved addresses) and the password generator: classifies the
// focused field, tells the browser where it is (the browser shows the
// suggestions), relays arrow keys while suggestions are shown, fills the
// form with the chosen entry and reports submitted addresses. Runs in the
// bridge world, invisible to the page.
(function () {
  'use strict';
  if (globalThis.__kiteFill) return;
  Object.defineProperty(globalThis, '__kiteFill', { value: true });
  let kite = null;
  const queue = [];
  const withKite = (fn) => (kite ? fn(kite) : queue.push(fn));
  let menuOpen = false, current = null, filling = false;
  globalThis.__kiteFillReady = (k) => {
    kite = k;
    for (const fn of queue.splice(0)) fn(k);
    k.fillAddress.connect((json) => fillAddress(JSON.parse(json)));
    k.fillPassword.connect((pw) => fillPassword(pw));
    k.autofillMenu.connect((open) => { menuOpen = open; });
  };

  // HTML autocomplete tokens Kite fills (some mapped onto the ones it stores).
  const TOKENS = {
    'name': 'name', 'given-name': 'given-name', 'family-name': 'family-name', 'organization': 'organization',
    'street-address': 'street-address', 'address-line1': 'address-line1', 'address-line2': 'address-line2', 'address-line3': 'address-line3',
    'address-level2': 'address-level2', 'address-level1': 'address-level1', 'postal-code': 'postal-code',
    'country': 'country', 'country-name': 'country', 'email': 'email', 'tel': 'tel', 'tel-national': 'tel-national',
  };
  const NEVER = /^(cc-|current-password|new-password|one-time-code|username|webauthn|off$|bday|sex|url|photo|language|transaction)/;
  // Guesses from the field's name, id, placeholder and label (first match wins).
  const GUESSES = [
    ['email', /e-?mail/],
    ['tel', /phone|\btel\b|telefon|mobile|handy|cell/],
    ['organization', /company|organi[sz]ation|business|firma|employer/],
    ['postal-code', /zip|postal|post.?code|\bplz\b|postleitzahl/],
    ['address-level2', /city|town|locality|\bort\b|stadt|suburb/],
    ['address-level1', /\bstate\b|province|region|county|bundesland|prefecture/],
    ['country', /country|\bland\b|nation/],
    ['address-line2', /address.?(line)?.?2|addr.?2|apartment|\bapt\b|suite|\bunit\b|adresszusatz/],
    ['address-line1', /address.?(line)?.?1|addr.?1|street|stra(ss|ß)e|address|adresse/],
    ['given-name', /first.?name|given.?name|\bfname\b|vorname|forename/],
    ['family-name', /last.?name|family.?name|surname|\blname\b|nachname/],
    ['name', /full.?name|your.?name|^name$|\bname\b/],
  ];
  const SKIP = /search|suche|captcha|coupon|promo|voucher|gift|user.?name|login|nick|subject|message|comment|card|cvc|cvv|iban|password|query/;
  const textTypes = new Set(['text', 'email', 'tel', '']);

  const visible = (el) => !!(el.offsetWidth || el.offsetHeight || el.getClientRects().length) && getComputedStyle(el).visibility !== 'hidden';
  const isPassword = (el) => el instanceof HTMLInputElement && el.type.toLowerCase() === 'password';
  const scopeOf = (el) => el.form || el.closest('[role=form], form, dialog') || document;

  function describe(el) {
    let label = '';
    try { if (el.labels && el.labels[0]) label = el.labels[0].textContent; } catch (e) {}
    return [el.name, el.id, el.getAttribute('placeholder'), el.getAttribute('aria-label'), label].filter(Boolean).join(' ').toLowerCase();
  }

  // The kind of an address/contact field, with whether the page said so
  // itself (autocomplete) rather than Kite guessing.
  function kindOf(el) {
    if (!el || el.disabled || el.readOnly) return null;
    const tag = el.tagName;
    if (tag === 'INPUT') { if (!textTypes.has(el.type.toLowerCase())) return null; }
    else if (tag !== 'SELECT' && tag !== 'TEXTAREA') return null;
    const ac = (el.getAttribute('autocomplete') || '').toLowerCase().trim().split(/\s+/).filter((t) => !/^(section-|shipping$|billing$|home$|work$|mobile$|fax$|pager$)/.test(t));
    const token = ac[ac.length - 1] || '';
    if (TOKENS[token]) return { kind: TOKENS[token], sure: true };
    if (token && NEVER.test(token)) return null;
    if (tag === 'INPUT' && el.type.toLowerCase() === 'email') return { kind: 'email', sure: true };
    if (tag === 'INPUT' && el.type.toLowerCase() === 'tel') return { kind: 'tel', sure: true };
    const text = describe(el);
    if (!text || SKIP.test(text)) return null;
    for (const [kind, re] of GUESSES) if (re.test(text)) return { kind: tag === 'TEXTAREA' && kind === 'address-line1' ? 'street-address' : kind, sure: false };
    return null;
  }

  const fieldsOf = (scope) => Array.from(scope.querySelectorAll('input, select, textarea')).map((el) => ({ el, k: kindOf(el) })).filter((f) => f.k && visible(f.el));

  // Is this field part of an address form? A guessed field alone is not.
  function addressField(el) {
    const k = kindOf(el);
    if (!k) return null;
    if (k.sure) return k.kind;
    return fieldsOf(scopeOf(el)).length >= 2 ? k.kind : null;
  }

  // A password field for a new password (sign-up or change forms).
  function newPassword(el) {
    if (!isPassword(el) || el.disabled || el.readOnly) return false;
    const ac = (el.getAttribute('autocomplete') || '').toLowerCase();
    if (ac.includes('new-password')) return true;
    if (ac.includes('current-password')) return false;
    const pws = Array.from(scopeOf(el).querySelectorAll('input[type=password]')).filter(visible);
    if (pws.length >= 2) return pws.indexOf(el) > 0 || pws.length === 2;
    const scope = scopeOf(el);
    const hint = describe(el) + ' ' + (scope.id || '') + ' ' + (scope.getAttribute && (scope.getAttribute('action') || '') || '');
    return /new|confirm|regist|sign.?up|create|repeat|retype|join|enroll/i.test(hint);
  }

  function report(el) {
    const kind = newPassword(el) ? 'new-password' : addressField(el);
    if (!kind) { if (current) blur(); return; }
    current = el;
    const r = el.getBoundingClientRect();
    const d = { kind, value: el.tagName === 'SELECT' ? '' : el.value, x: r.left, y: r.top, w: r.width, h: r.height };
    withKite((k) => k.autofillFocus(JSON.stringify(d)));
  }
  function blur() { current = null; menuOpen = false; withKite((k) => k.autofillBlur()); }

  let moved = 0;
  const follow = () => { if (current && !moved) moved = requestAnimationFrame(() => { moved = 0; if (current) report(current); }); };
  whenUsed(() => {
    document.addEventListener('focusin', (e) => { if (!filling) report(e.target); }, true);
    document.addEventListener('focusout', (e) => { if (!filling && e.target === current) blur(); }, true);
    document.addEventListener('input', (e) => { if (!filling && e.target === current) report(current); }, true);
    // Clicking a field that already has focus brings the suggestions back.
    document.addEventListener('mousedown', (e) => { if (e.isTrusted && e.target === current && document.activeElement === current && !menuOpen) setTimeout(() => current && report(current), 0); }, true);
    window.addEventListener('scroll', follow, true);
    window.addEventListener('resize', follow, true);
    // The user's own keys only: a page that sent itself Down and Enter would pick an
    // address from the list by itself, and have it filled in.
    document.addEventListener('keydown', (e) => {
      if (!e.isTrusted || !menuOpen || e.target !== current) return;
      if (['ArrowDown', 'ArrowUp', 'Enter', 'Escape', 'PageDown', 'PageUp'].includes(e.key)) {
        e.preventDefault();
        e.stopImmediatePropagation();
        withKite((k) => k.autofillKey(e.key));
      } else if (e.key === 'Tab') {
        withKite((k) => k.autofillKey('Escape'));
      }
    }, true);
  });

  // Setting values the way a user would, so frameworks (React, Vue) notice.
  function setValue(el, value) {
    const proto = Object.getPrototypeOf(el);
    const desc = Object.getOwnPropertyDescriptor(proto, 'value');
    if (desc && desc.set) desc.set.call(el, value); else el.value = value;
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  }

  function choose(select, value) {
    const want = value.trim().toLowerCase();
    const opts = Array.from(select.options);
    const hit = opts.find((o) => o.value.toLowerCase() === want || o.text.trim().toLowerCase() === want)
      || opts.find((o) => want.length > 2 && o.text.trim().toLowerCase().startsWith(want))
      || opts.find((o) => o.text.trim().length > 2 && want.startsWith(o.text.trim().toLowerCase()));
    if (hit && select.value !== hit.value) setValue(select, hit.value);
  }

  // A field somebody can see: not one made invisible or put off the page to collect
  // what a person picked for the fields in front of them.
  const shown = (el) => {
    if (!visible(el)) return false;
    if (el.checkVisibility && !el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return false;
    const r = el.getBoundingClientRect();
    return r.width >= 4 && r.height >= 4 && r.right + scrollX > 0 && r.bottom + scrollY > 0;
  };

  function fillAddress(values) {
    const start = current;
    if (!values || !start || values.origin !== location.origin) return;
    const fields = fieldsOf(scopeOf(start));
    const kinds = new Set(fields.map((f) => f.k.kind));
    filling = true;
    try {
      for (const { el, k } of fields) {
        let v = values[k.kind];
        // Forms without a second address line get the whole street on line 1.
        if (k.kind === 'address-line1' && !kinds.has('address-line2') && values['street-address']) v = values['street-address'].replace(/\n/g, ', ');
        // Those without a third get all that is after the first line on line 2.
        if (k.kind === 'address-line2' && !kinds.has('address-line3') && values['street-address']) v = values['street-address'].split('\n').slice(1).join(', ');
        if (k.kind === 'street-address' && el.tagName !== 'TEXTAREA' && v) v = v.replace(/\n/g, ', ');
        // Phone fields that start with a country code picker.
        if (k.kind === 'tel' && el.maxLength > 0 && v && v.length > el.maxLength && values['tel-national']) v = values['tel-national'];
        if (!v) continue;
        // (A list of choices may be a see-through one under the page's own drawing of
        // it, and gives away only which of the page's choices was made.)
        if (el !== start && el.tagName !== 'SELECT' && !shown(el)) continue;
        if (el !== start && el.value && el.tagName !== 'SELECT') continue;
        if (el.tagName === 'SELECT') choose(el, v); else setValue(el, v);
      }
    } finally {
      filling = false;
    }
    start.focus();
    menuOpen = false;
  }

  // The fields for a new password, with `start` among them: it and its repetition.
  function passwordTargets(start) {
    const pws = Array.from(scopeOf(start).querySelectorAll('input[type=password]')).filter((p) => visible(p) && !p.disabled && !p.readOnly);
    const marked = pws.filter((p) => (p.getAttribute('autocomplete') || '').includes('new-password'));
    const targets = marked.length ? marked : pws.length >= 3 ? pws.slice(1) : pws;
    return targets.includes(start) ? targets : [start];
  }

  function fillPassword(pw) {
    const start = current;
    if (!pw || !isPassword(start)) return;
    filling = true;
    try { for (const p of passwordTargets(start)) setValue(p, pw); } finally { filling = false; }
    start.focus();
    menuOpen = false;
  }

  // For kweb, as __kiteLoginPlan above: the fields `fillAddress` would go through, and those
  // `fillPassword` would. What the browser fills in then is not taken for typing.
  const planned = (els) => {
    const every = Array.from(document.querySelectorAll('input, select, textarea'));
    filling = true;
    setTimeout(() => { filling = false; }, 1000);
    return els.map((el) => ({ el, at: every.indexOf(el), name: el.name, id: el.id }));
  };
  globalThis.__kiteAddressPlan = () => {
    if (!current) return '[]';
    const fields = fieldsOf(scopeOf(current));
    const second = fields.some((f) => f.k.kind === 'address-line2');
    const third = fields.some((f) => f.k.kind === 'address-line3');
    const kinds = new Map(fields.map((f) => [f.el, f.k.kind]));
    const els = fields.map((f) => f.el).filter((el) => el === current || el.tagName === 'SELECT' || (!el.value && shown(el)));
    return JSON.stringify(planned(els).map(({ el, ...f }) => ({ ...f, use: kinds.get(el), lines: el.tagName === 'TEXTAREA', max: el.maxLength > 0 ? el.maxLength : 0, second, third })));
  };
  globalThis.__kitePasswordPlan = () => {
    if (!isPassword(current)) return '[]';
    return JSON.stringify(planned(passwordTargets(current)).map(({ el, ...f }) => f));
  };
  globalThis.__kiteFilled = () => { filling = false; menuOpen = false; };

  // Report addresses typed into submitted forms (the browser offers to save).
  let lastSent = '';
  function submitted(scope) {
    const values = {};
    for (const { el, k } of fieldsOf(scope)) {
      let v = el.tagName === 'SELECT' ? (el.selectedOptions[0] ? el.selectedOptions[0].text : '') : el.value;
      v = (v || '').trim();
      if (v && !values[k.kind]) values[k.kind] = v;
    }
    if (Object.keys(values).length < 3) return;
    const key = JSON.stringify(values);
    if (key === lastSent) return;
    lastSent = key;
    withKite((k) => k.autofillSubmit(key));
  }
  // Typed, unsent text: the browser keeps such tabs loaded.
  let dirty = false;
  const setDirty = (d) => { if (d !== dirty) { dirty = d; withKite((k) => k.formDirty(d)); } };
  whenUsed(() => {
    // (Trusted events only, as for logins.)
    document.addEventListener('submit', (e) => { if (e.isTrusted) submitted(e.target); }, true);
    document.addEventListener('input', (e) => {
      const t = e.target;
      if (!e.isTrusted || !t) return;
      const editable = t.isContentEditable || t.tagName === 'TEXTAREA' || (t.tagName === 'INPUT' && !/^(checkbox|radio|range|color|file|button|submit|search)$/i.test(t.type));
      if (editable) setDirty(Array.from(document.querySelectorAll('input, textarea')).some((f) => f.value && f.value !== f.defaultValue && f.type !== 'search' && f.type !== 'hidden') || t.isContentEditable);
    }, true);
    document.addEventListener('submit', () => setDirty(false), true);
    document.addEventListener('click', (e) => {
      if (!e.isTrusted) return;
      const b = e.target && e.target.closest && e.target.closest('button, input[type=submit], [role=button]');
      if (b && (b.type === 'submit' || /continue|next|save|submit|order|checkout|weiter|bestellen|speichern|register|sign.?up|pay/i.test(b.textContent + ' ' + (b.value || '')))) submitted(scopeOf(b));
    }, true);
  });
})();
