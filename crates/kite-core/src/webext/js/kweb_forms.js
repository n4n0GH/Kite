// Logins and form autofill in the pages kweb shows: forms.js in Kite's world of every
// document, given this in place of QtWebEngine's web channel (qml/KwebPage.qml hears it).
//
// Kite's world is no wall in kweb: a page that sets out to can come into it. So nothing
// saved is ever handed to it. It says which fields there are (__kiteLoginPlan and the like,
// asked for by Kite) and the engine writes into them (servo-script's fill.rs), where the
// document is the one the engine says it is. What a page could do from in here is say that
// it has a login form, which it can also have.
(() => {
  const send = (m, ...a) => __kwebPost('kite-forms', JSON.stringify({ m, a }));
  const handlers = {};
  const signal = (name) => ({ connect: (fn) => { handlers[name] = fn; } });
  globalThis.__kiteFormsMenu = (open) => handlers.autofillMenu(open);
  const k = {
    formSubmitted: (json) => send('formSubmitted', json),
    loginFormFound: (empty) => send('loginFormFound', empty),
    autofillFocus: (json) => send('autofillFocus', json, innerWidth, innerHeight),
    autofillBlur: () => send('autofillBlur'),
    autofillKey: (key) => send('autofillKey', key),
    autofillSubmit: (json) => send('autofillSubmit', json),
    formDirty: () => {},   // (js/kweb_keep.js says that.)
    fillLogin: signal('fillLogin'),
    fillAddress: signal('fillAddress'),
    fillPassword: signal('fillPassword'),
    autofillMenu: signal('autofillMenu'),
  };
  // A new document in the place of the one before, or one that Back brought again.
  send('here');
  addEventListener('pageshow', (e) => { if (e.persisted) { send('here'); globalThis.__kiteLoginAgain(); } });
  globalThis.__kiteFormsReady(k);
  globalThis.__kiteFillReady(k);
})();
