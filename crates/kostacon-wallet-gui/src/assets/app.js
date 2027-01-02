/* ==========================================================================
   KoStacon Wallet — local web GUI (loopback) application script.

   Security notes baked into this file:
   - The session token is read from a <meta> tag and sent only in the
     X-Kostacon-Token header for same-origin /api/* fetches.
   - Seeds, wallet passwords and backup passwords are kept in memory only,
     never in browser storage (local or session), URLs, cookies or logs. The
     only sessionStorage value is the name of a freshly created wallet whose seed
     backup has not been confirmed yet (not secret).
   - navigator.clipboard is used only from an explicit user click after a
     warning dialog; seed phrases are copied only after a second confirmation.
   - All dynamic text is escaped before it enters innerHTML.
   ========================================================================== */
(() => {
  'use strict';

  const TOKEN = (document.querySelector('meta[name="kostacon-token"]') || {}).content || '';
  const PENDING_KEY = 'kostacon.pendingSeedBackup';
  const UI_SCALE_KEY = 'kostacon.uiScale';
  const SCREENS = ['dashboard', 'send', 'receive', 'history', 'subaddresses', 'contacts', 'settings', 'help'];
  const MAX_AUTOLOCK = 86400;
  const DEFAULT_AUTOLOCK = 300;
  const MAX_FILE_BYTES = 2 * 1024 * 1024;

  /* ------------------------------------------------------------------ */
  /* Inline icon set (no external assets)                               */
  /* ------------------------------------------------------------------ */

  const ICONS = {
    shield: '<path d="M12 3 4.5 6v5.5c0 4.4 3.1 8.1 7.5 9.5 4.4-1.4 7.5-5.1 7.5-9.5V6L12 3Z"/><path d="m9 12 2 2 4-4"/>',
    wallet: '<rect x="3" y="6" width="18" height="14" rx="2.5"/><path d="M3 10h18"/><path d="M16 15h2"/>',
    dashboard: '<rect x="3" y="3" width="7" height="9" rx="1.5"/><rect x="14" y="3" width="7" height="5" rx="1.5"/><rect x="14" y="12" width="7" height="9" rx="1.5"/><rect x="3" y="16" width="7" height="5" rx="1.5"/>',
    send: '<path d="M7 17 17 7"/><path d="M8 7h9v9"/>',
    receive: '<path d="M17 7 7 17"/><path d="M16 17H7V8"/>',
    history: '<path d="M3 12a9 9 0 1 0 3-6.7"/><path d="M3 4v5h5"/><path d="M12 7v5l3 2"/>',
    subaddresses: '<path d="m12 3 9 5-9 5-9-5 9-5Z"/><path d="m3 12 9 5 9-5"/><path d="m3 16 9 5 9-5"/>',
    contacts: '<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>',
    settings: '<path d="M4 6h9"/><path d="M17 6h3"/><circle cx="15" cy="6" r="2"/><path d="M4 12h3"/><path d="M11 12h9"/><circle cx="9" cy="12" r="2"/><path d="M4 18h9"/><path d="M17 18h3"/><circle cx="15" cy="18" r="2"/>',
    help: '<circle cx="12" cy="12" r="9"/><path d="M9.1 9a3 3 0 0 1 5.8 1c0 2-3 2.2-3 4"/><path d="M12 17h.01"/>',
    lock: '<rect x="4" y="11" width="16" height="10" rx="2.5"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>',
    unlock: '<rect x="4" y="11" width="16" height="10" rx="2.5"/><path d="M8 11V7a4 4 0 0 1 7.5-2"/>',
    copy: '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>',
    eye: '<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z"/><circle cx="12" cy="12" r="3"/>',
    eyeOff: '<path d="M9.9 4.2A10.6 10.6 0 0 1 12 4c6.5 0 10 8 10 8a17.6 17.6 0 0 1-3.2 4.3"/><path d="M6.6 6.6A17 17 0 0 0 2 12s3.5 8 10 8a9.7 9.7 0 0 0 5.4-1.6"/><path d="M9.9 9.9a3 3 0 0 0 4.2 4.2"/><path d="m2 2 20 20"/>',
    check: '<path d="m5 12 4.5 4.5L19 7"/>',
    checkCircle: '<circle cx="12" cy="12" r="9"/><path d="m8.5 12.2 2.4 2.4 4.6-5"/>',
    alert: '<path d="M10.3 3.9 2.6 17a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z"/><path d="M12 9v4"/><path d="M12 17h.01"/>',
    info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5"/><path d="M12 8h.01"/>',
    refresh: '<path d="M21 12a9 9 0 0 1-15.5 6.2L3 16"/><path d="M3 21v-5h5"/><path d="M3 12a9 9 0 0 1 15.5-6.2L21 8"/><path d="M21 3v5h-5"/>',
    plus: '<path d="M12 5v14"/><path d="M5 12h14"/>',
    download: '<path d="M12 3v12"/><path d="m7 10 5 5 5-5"/><path d="M4 21h16"/>',
    upload: '<path d="M12 16V4"/><path d="m7 9 5-5 5 5"/><path d="M4 20h16"/>',
    edit: '<path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/>',
    trash: '<path d="M3 6h18"/><path d="M8 6V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/>',
    x: '<path d="M18 6 6 18"/><path d="m6 6 12 12"/>',
    chevronLeft: '<path d="m15 18-6-6 6-6"/>',
    arrowRight: '<path d="M5 12h14"/><path d="m13 6 6 6-6 6"/>',
    qr: '<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><path d="M14 14h3v3h-3z"/><path d="M21 14v.01"/><path d="M21 17v4h-4"/><path d="M14 21v-3"/><path d="M17 21h.01"/>',
    clock: '<circle cx="12" cy="13" r="8"/><path d="M12 9v4l2.5 2"/><path d="M9 2h6"/>',
    globe: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3a14 14 0 0 1 0 18 14 14 0 0 1 0-18Z"/>',
    cube: '<path d="m12 2 9 5v10l-9 5-9-5V7l9-5Z"/><path d="m3 7 9 5 9-5"/><path d="M12 12v10"/>',
    key: '<circle cx="7.5" cy="15.5" r="4.5"/><path d="m10.5 12.5 8-8"/><path d="m16 7 2.5 2.5"/><path d="m19 4 2 2"/>',
    clipboard: '<rect x="8" y="2" width="8" height="4" rx="1"/><path d="M8 4H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V6a2 2 0 0 0-2-2h-2"/>',
    timer: '<circle cx="12" cy="13" r="8"/><path d="M12 9v4l2.5 2"/><path d="M9 2h6"/>',
    file: '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8l-5-5Z"/><path d="M14 3v5h5"/>',
    userPlus: '<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M19 8v6"/><path d="M22 11h-6"/>'
  };

  function icon(name, cls) {
    const body = ICONS[name] || '';
    return '<svg class="icon' + (cls ? ' ' + cls : '') + '" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + body + '</svg>';
  }

  /* ------------------------------------------------------------------ */
  /* State factories                                                     */
  /* ------------------------------------------------------------------ */

  function freshOnboard() {
    return { name: '', password: '', password2: '', phrase: '', passphrase: '', start_height: '0', backup_text: '', backupFileName: '', backup_password: '', import_password: '', import_password2: '', errors: {}, formError: null, busy: false };
  }
  function freshLock() { return { name: '', password: '', errors: {}, formError: null, busy: false }; }
  function freshReceive() { return { amount: '', qr: null, error: null, loading: false }; }
  function freshSend() { return { stage: 'form', address: '', amount: '', fee: '', uri: '', confirm: '', errors: {}, formError: null, busy: false, quote: null, receipt: null }; }
  function freshPrefs() { return { theme: 'dark', language: 'en', autolock_secs: String(DEFAULT_AUTOLOCK), color: true, auto_update: true, ui_scale: readUiScale(), errors: {}, formError: null, busy: false }; }
  function freshNode() { return { url: '', error: null, busy: false, testBusy: false, test: null }; }
  function freshDevnet() { return { checked: false, reachable: null, busy: false, started: false, connectBusy: false, error: null, data: null }; }
  function freshPw() { return { current: '', next: '', next2: '', errors: {}, formError: null, busy: false }; }
  function freshSeedForm() { return { password: '', confirm: '', errors: {}, formError: null, busy: false }; }
  function freshBackupForm() { return { password: '', password2: '', errors: {}, formError: null, busy: false }; }
  function freshImport() { return { text: '', mode: 'merge', fileName: '', report: null, error: null, busy: false }; }
  function freshStrength() { return { score: null, label: '', feedback: [], valid: false, error: null, target: null, timer: 0, seq: 0 }; }
  function freshSeedGate() { return { password: '', confirm: '', revealed: false, saved: false, seed: null, errors: {}, formError: null, busy: false }; }

  const app = {
    state: null,
    stateAt: 0,
    messages: {},
    lang: 'en',
    screen: 'dashboard',
    onboarding: null,
    onboard: freshOnboard(),
    bootError: null,
    autoLocked: false,
    pendingBackup: null,
    tickBusy: false,
    lastSyncAt: 0,
    balance: null,
    height: null,
    history: [],
    sync: { status: 'idle', error: null },
    addresses: [],
    addressesLoaded: false,
    currentAddress: null,
    addressesBusy: false,
    contacts: [],
    contactsLoaded: false,
    receive: freshReceive(),
    send: freshSend(),
    historyFilter: 'all',
    lock: freshLock(),
    prefs: freshPrefs(),
    node: freshNode(),
    devnet: freshDevnet(),
    pw: freshPw(),
    seedForm: freshSeedForm(),
    seed: null,
    backupForm: freshBackupForm(),
    contactForm: null,
    importForm: freshImport(),
    strength: freshStrength(),
    seedGate: freshSeedGate(),
    modal: null,
    modalOpener: null,
    faucetBusy: false
  };

  /* ------------------------------------------------------------------ */
  /* Small helpers                                                       */
  /* ------------------------------------------------------------------ */

  const ESCAPES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
  function esc(value) {
    return String(value === null || value === undefined ? '' : value).replace(/[&<>"']/g, (ch) => ESCAPES[ch]);
  }
  function t(key, vars) {
    let text = Object.prototype.hasOwnProperty.call(app.messages, key) ? app.messages[key] : key;
    if (vars) {
      Object.keys(vars).forEach((name) => {
        text = text.split('{' + name + '}').join(String(vars[name]));
      });
    }
    return text;
  }
  function e(key) { return esc(t(key)); }
  function ia(obj, key) {
    return obj && obj.errors && obj.errors[key] ? ' aria-invalid="true"' : '';
  }
  function err(obj, key) {
    const message = obj && obj.errors && obj.errors[key];
    return message ? '<p class="field-error" role="alert">' + icon('alert') + '<span>' + esc(message) + '</span></p>' : '';
  }
  function formErr(obj) {
    return obj && obj.formError ? '<div class="alert alert-danger" role="alert">' + icon('alert') + '<div>' + esc(obj.formError) + '</div></div>' : '';
  }
  function logo(cls) { return '<div class="brand-mark' + (cls ? ' ' + cls : '') + '" aria-hidden="true">K</div>'; }
  function shortHash(value) {
    const text = String(value || '');
    return text.length > 18 ? text.slice(0, 10) + '…' + text.slice(-6) : text;
  }
  function loadingBlock(text) {
    return '<div class="loading-block"><span class="spinner spinner-lg"></span><span>' + esc(text || t('common.loading')) + '</span></div>';
  }
  function loadingRows(count) {
    let out = '<div class="skeleton">';
    for (let i = 0; i < (count || 3); i++) out += '<div class="skeleton-row"></div>';
    return out + '</div>';
  }
  function emptyState(ico, text, actionHtml) {
    return '<div class="empty"><span class="empty-ico">' + icon(ico) + '</span><p>' + esc(text) + '</p>' + (actionHtml || '') + '</div>';
  }
  function screenHead(title, subtitle, actions) {
    return '<header class="screen-head"><div><h1>' + esc(title) + '</h1>' + (subtitle ? '<p class="screen-sub">' + esc(subtitle) + '</p>' : '') + '</div>' + (actions ? '<div class="screen-actions">' + actions + '</div>' : '') + '</header>';
  }
  function setPath(path, value) {
    const parts = path.split('.');
    let obj = app;
    for (let i = 0; i < parts.length - 1; i++) {
      obj = obj[parts[i]];
      if (!obj) return;
    }
    obj[parts[parts.length - 1]] = value;
  }
  /* ------------------------------------------------------------------ */
  /* API client                                                          */
  /* ------------------------------------------------------------------ */

  class ApiFailure extends Error {
    constructor(status, code, message, field, hint) {
      super(message || code || ('HTTP ' + status));
      this.status = status;
      this.code = code || 'error';
      this.field = field || null;
      this.hint = hint || null;
    }
  }

  async function api(path, options) {
    const opts = options || {};
    const method = opts.method || 'GET';
    const headers = { 'X-Kostacon-Token': TOKEN };
    const init = { method: method, headers: headers, cache: 'no-store', credentials: 'omit', redirect: 'error', referrerPolicy: 'no-referrer' };
    if (opts.body !== undefined) {
      headers['Content-Type'] = 'application/json';
      init.body = JSON.stringify(opts.body);
    }
    let response = null;
    try {
      response = await fetch(path, init);
    } catch (networkError) {
      throw new ApiFailure(0, 'network', t('node.not_running'));
    }
    let payload = null;
    try { payload = await response.json(); } catch (parseError) { payload = null; }
    if (!response.ok || !payload || payload.ok !== true) {
      const info = (payload && payload.error) || {};
      throw new ApiFailure(response.status, info.code || ('http_' + response.status), info.message || ('HTTP ' + response.status), info.field || null, info.hint || null);
    }
    return payload.data;
  }

  /* Map server error codes to friendly localized messages where possible. */
  function friendlyError(failure, context) {
    if (!failure) return t('common.error');
    const code = failure.code || '';
    if (code === 'confirmation_required') {
      if (context === 'seed') return t('backup.seed_confirm');
      if (context === 'send') return t('send.confirm_phrase');
      return t('send.invalid');
    }
    const map = {
      invalid_password: 'lock.incorrect',
      password_required: 'lock.weak',
      password_too_short: 'lock.weak',
      password_too_long: 'lock.weak',
      password_too_weak: 'lock.weak',
      wallet_already_exists: 'wallet.exists',
      wallet_not_found: 'wallet.not_found',
      no_wallet: 'onboarding.no_wallets',
      insufficient_funds: 'send.insufficient',
      below_dust: 'send.dust',
      amount_zero: 'send.dust',
      chain_error: 'node.not_running',
      network: 'node.not_running',
      locked: 'web.session_locked',
      no_active_wallet: 'web.session_locked',
      required: 'send.invalid',
      invalid_type: 'send.invalid',
      invalid_uri: 'send.scan_uri',
      address_required: 'send.recipient_required',
      invalid_address: 'send.invalid',
      invalid_amount: 'send.invalid',
      invalid_fee: 'send.invalid',
      invalid_mnemonic: 'send.invalid',
      mnemonic_empty: 'send.invalid',
      invalid_wallet_name: 'send.invalid',
      invalid_node_url: 'settings.node_help',
      invalid_autolock: 'settings.autolock_help'
    };
    const key = map[code];
    let base = key ? t(key) : (failure.message || t('common.error'));
    // v0.5.1: the server attaches a concrete next step (for example start
    // kostacon-devnet or check your password) to humanized wallet errors.
    if (failure.hint && base.indexOf(failure.hint) === -1) base = base + ' ' + failure.hint;
    const hintKey = errorHintKey(code, context);
    if (hintKey && Object.prototype.hasOwnProperty.call(app.messages, hintKey)) {
      base = base + ' ' + t('errors.what_to_do') + ' ' + t(hintKey);
    }
    return base;
  }

  /* v0.8.0: every humanized error ends with an actionable next step. */
  function errorHintKey(code, context) {
    if (context === 'node' || code === 'chain_error' || code === 'network' || code === 'devnet_error') return 'errors.hint_node';
    const map = {
      invalid_password: 'errors.hint_locked',
      password_required: 'errors.hint_weak_password',
      password_too_short: 'errors.hint_weak_password',
      password_too_long: 'errors.hint_weak_password',
      password_too_weak: 'errors.hint_weak_password',
      wallet_already_exists: 'errors.hint_wallet_exists',
      wallet_not_found: 'errors.hint_wallet_exists',
      no_wallet: 'errors.hint_wallet_exists',
      insufficient_funds: 'errors.hint_insufficient_funds',
      below_dust: 'errors.hint_insufficient_funds',
      amount_zero: 'errors.hint_insufficient_funds',
      locked: 'errors.hint_locked',
      no_active_wallet: 'errors.hint_locked',
      invalid_address: 'errors.hint_invalid_address',
      address_required: 'errors.hint_invalid_address',
      invalid_uri: 'errors.hint_invalid_address',
      invalid_mnemonic: 'errors.hint_invalid_mnemonic',
      mnemonic_empty: 'errors.hint_invalid_mnemonic',
      invalid_node_url: 'errors.hint_invalid_node_url'
    };
    return map[code] || 'errors.hint_generic';
  }

  /* Server advisories from password_strength() are English; translate the
     handful of known phrases when the UI is Russian. */
  const STRENGTH_RU = {
    'use at least 8 characters': 'используйте не менее 8 символов',
    '12 or more characters are recommended': 'рекомендуется не менее 12 символов',
    'mix upper-case, lower-case, digits and symbols': 'смешивайте заглавные и строчные буквы, цифры и символы',
    'avoid repeated characters': 'избегайте повторяющихся символов',
    "avoid common words such as 'password' or 'wallet'": 'избегайте распространённых слов, например «password» или «wallet»',
    'good length; store it in a password manager': 'хорошая длина; храните пароль в менеджере паролей'
  };
  function localizeAdvisory(line) {
    if (app.lang === 'ru' && Object.prototype.hasOwnProperty.call(STRENGTH_RU, line)) return STRENGTH_RU[line];
    return line;
  }

  /* ------------------------------------------------------------------ */
  /* Theme, catalog, state                                               */
  /* ------------------------------------------------------------------ */

  function applyTheme() {
    const theme = app.state && app.state.settings && app.state.settings.theme === 'light' ? 'light' : 'dark';
    document.documentElement.dataset.theme = theme;
  }

  /* UI scale is a local display preference (4K/HiDPI), never sent to the server. */
  function readUiScale() {
    try {
      const stored = sessionStorage.getItem(UI_SCALE_KEY);
      return ['100', '125', '150', '200'].includes(stored) ? stored : '100';
    } catch (notAvailable) {
      return '100';
    }
  }

  function applyUiScale(value) {
    const scale = ['100', '125', '150', '200'].includes(String(value)) ? String(value) : '100';
    const factor = Number(scale) / 100;
    document.documentElement.dataset.scale = scale;
    document.documentElement.style.fontSize = (16 * factor) + 'px';
    // `zoom` scales the px-based layout uniformly on 4K/HiDPI displays.
    document.documentElement.style.zoom = String(factor);
    return scale;
  }

  function scaleLabel(value) {
    if (value === '125') return t('settings.scale_125');
    if (value === '150') return t('settings.scale_150');
    if (value === '200') return t('settings.scale_200');
    return t('settings.scale_100');
  }

  function setState(state) {
    app.state = state;
    app.stateAt = Date.now();
    applyTheme();
    applyUiScale(readUiScale());
  }

  async function refreshCatalog(lang) {
    const data = await api('/api/i18n?language=' + encodeURIComponent(lang));
    app.lang = data.language;
    app.messages = data.messages || {};
    document.documentElement.lang = data.language === 'ru' ? 'ru' : 'en';
    return data;
  }

  function applyStaticI18n() {
    document.title = t('app.title');
    document.querySelectorAll('[data-i18n]').forEach((el) => {
      el.textContent = t(el.getAttribute('data-i18n'));
    });
  }

  function readPendingBackup() {
    try { return sessionStorage.getItem(PENDING_KEY); } catch (notAvailable) { return null; }
  }
  function setPendingBackup(name) {
    app.pendingBackup = name;
    try { sessionStorage.setItem(PENDING_KEY, name); } catch (notAvailable) { /* flag is an optimisation only */ }
  }
  function clearPendingBackup() {
    app.pendingBackup = null;
    try { sessionStorage.removeItem(PENDING_KEY); } catch (notAvailable) { /* ignore */ }
  }

  function resetWalletData() {
    app.balance = null;
    app.height = null;
    app.history = [];
    app.sync = { status: 'idle', error: null };
    app.lastSyncAt = 0;
    app.addresses = [];
    app.addressesLoaded = false;
    app.currentAddress = null;
    app.addressesBusy = false;
    app.contacts = [];
    app.contactsLoaded = false;
    app.receive = freshReceive();
    app.send = freshSend();
    app.historyFilter = 'all';
    app.seedGate = freshSeedGate();
    app.node = freshNode();
    app.nodeTestBusy = false;
  }

  /* Drop every secret-bearing form field and transient wallet view from
     memory. Called on lock, auto-lock and on leaving onboarding. */
  function clearSensitive() {
    app.onboard = freshOnboard();
    app.onboarding = null;
    app.seedGate = freshSeedGate();
    app.seed = null;
    app.pw = freshPw();
    app.seedForm = freshSeedForm();
    app.backupForm = freshBackupForm();
    app.lock = freshLock();
    app.contactForm = null;
    app.importForm = freshImport();
    app.strength = freshStrength();
    app.modal = null;
    app.modalOpener = null;
  }

  function handleAuthError(failure) {
    if (!failure || !failure.code) return false;
    if (failure.code === 'unauthorized') {
      app.modal = null;
      app.bootError = failure.message || t('common.error');
      render();
      return true;
    }
    if (failure.code === 'locked' || failure.code === 'no_active_wallet') {
      lockFromServer();
      return true;
    }
    return false;
  }

  function handleUnexpected(failure) {
    if (!failure) { toast(t('common.error'), 'error'); return; }
    if (handleAuthError(failure)) return;
    toast(friendlyError(failure, 'general'), 'error');
  }

  function lockFromServer() {
    clearSensitive();
    resetWalletData();
    app.autoLocked = true;
    app.onboarding = null;
    render();
    api('/api/state').then((state) => {
      if (state && !state.unlocked) { setState(state); render(); }
    }).catch(() => { /* deterministic local failure; state refresh is best effort */ });
  }

  async function lockNow() {
    if (!app.state || !app.state.unlocked) return;
    try {
      const data = await api('/api/wallets/lock', { method: 'POST', body: {} });
      setState(data.state);
    } catch (failure) {
      if (handleAuthError(failure)) return;
      toast(friendlyError(failure, 'lock'), 'error');
      return;
    }
    clearSensitive();
    resetWalletData();
    app.autoLocked = false;
    render();
    toast(t('wallet.locked'), 'success');
  }

  /* ------------------------------------------------------------------ */
  /* Toasts, downloads, clipboard                                        */
  /* ------------------------------------------------------------------ */

  function toast(message, kind, ms) {
    const root = document.getElementById('toast-root');
    if (!root) return;
    const el = document.createElement('div');
    el.className = 'toast toast-' + (kind || 'success');
    el.setAttribute('role', kind === 'error' ? 'alert' : 'status');
    const ico = kind === 'error' || kind === 'warn' ? 'alert' : 'checkCircle';
    el.innerHTML = icon(ico) + '<div class="toast-msg">' + esc(message) + '</div><button type="button" class="toast-close" aria-label="' + e('common.close') + '">' + icon('x', 'icon-sm') + '</button>';
    root.appendChild(el);
    const timer = window.setTimeout(() => { if (el.isConnected) el.remove(); }, ms || 6000);
    el.querySelector('.toast-close').addEventListener('click', () => { window.clearTimeout(timer); el.remove(); });
  }

  function downloadFile(filename, text, mime) {
    const blob = new Blob([text], { type: mime || 'application/octet-stream' });
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = filename;
    link.rel = 'noopener';
    document.body.appendChild(link);
    link.click();
    link.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 2000);
  }

  async function copyText(text) {
    if (!navigator.clipboard || typeof navigator.clipboard.writeText !== 'function') {
      throw new Error('clipboard unavailable');
    }
    await navigator.clipboard.writeText(text);
  }

  async function clearClipboard() {
    try {
      await copyText('');
      toast(t('web.clipboard_cleared'), 'success');
    } catch (failure) {
      toast(t('common.error'), 'error');
    }
  }

  function resolveCopy(kind, id) {
    if (kind === 'address') {
      const item = id !== null && id !== undefined ? app.addresses.find((a) => String(a.index) === String(id)) : app.currentAddress;
      if (item) return { text: item.address, title: t('receive.copy_address'), warning: t('receive.copy_warning'), toast: t('receive.copy_warning') };
      return null;
    }
    if (kind === 'uri') {
      if (app.receive.qr && app.receive.qr.uri) return { text: app.receive.qr.uri, title: t('receive.uri'), warning: t('receive.copy_warning'), toast: t('receive.copy_warning') };
      return null;
    }
    if (kind === 'contact') {
      const contact = app.contacts.find((c) => String(c.id) === String(id));
      if (contact) return { text: contact.address, title: t('receive.copy_address'), warning: t('receive.copy_warning'), toast: t('receive.copy_warning') };
      return null;
    }
    if (kind === 'seed-gate') {
      const gate = app.seedGate;
      if (gate && gate.seed && gate.seed.mnemonic) return { text: gate.seed.mnemonic, title: t('generate.copy'), warning: t('backup.copy_warning'), toast: t('generate.copied') };
      return null;
    }
    if (kind === 'seed') {
      if (app.seed && app.seed.mnemonic) return { text: app.seed.mnemonic, title: t('backup.copy'), warning: t('backup.copy_warning'), toast: t('backup.copy_warning') };
      return null;
    }
    return null;
  }

  function openCopyModal(kind, id) {
    const info = resolveCopy(kind, id === undefined ? null : id);
    if (!info) return;
    openModal({ type: 'copy', title: info.title, warning: info.warning, text: info.text, toast: info.toast });
  }

  async function runCopyConfirm() {
    const modal = app.modal;
    if (!modal || modal.type !== 'copy') return;
    const text = modal.text;
    try {
      await copyText(text);
      closeModal();
      toast(modal.toast, 'warn', 8000);
    } catch (failure) {
      closeModal();
      toast(t('common.error'), 'error');
    }
  }

  /* ------------------------------------------------------------------ */
  /* Navigation                                                          */
  /* ------------------------------------------------------------------ */

  function navigate(screen) {
    if (!SCREENS.includes(screen)) screen = 'dashboard';
    const changed = app.screen !== screen;
    app.screen = screen;
    try { history.replaceState(null, '', '#/' + screen); } catch (notAvailable) { /* ignore */ }
    if (changed) window.scrollTo(0, 0);
    onEnterScreen(screen);
    render();
  }

  function onEnterScreen(screen) {
    const state = app.state;
    if (!state || !state.unlocked) return;
    if (screen === 'settings') {
      syncPrefsFromSettings(state.settings);
      syncNodeFromSettings(state.settings);
      app.pw = freshPw();
      app.seedForm = freshSeedForm();
      app.backupForm = freshBackupForm();
      app.strength = freshStrength();
    }
    if (screen === 'dashboard' || screen === 'history') {
      if (Date.now() - app.lastSyncAt > 4000) syncNow(false);
    }
    if (screen === 'receive') {
      if (!app.currentAddress) {
        loadAddresses().then((ok) => { if (ok) return loadQr(false); return false; }).catch((failure) => handleUnexpected(failure));
      } else if (!app.receive.qr && !app.receive.loading) {
        loadQr(false).catch((failure) => handleUnexpected(failure));
      }
    }
    if (screen === 'subaddresses' && !app.addressesLoaded) {
      loadAddresses().then(() => { if (app.screen === 'subaddresses') render(); }).catch((failure) => handleUnexpected(failure));
    }
    if (screen === 'contacts' && !app.contactsLoaded) {
      loadContacts().then(() => { if (app.screen === 'contacts') render(); }).catch((failure) => handleUnexpected(failure));
    }
    if (screen === 'send') {
      if (app.send.stage === 'success') app.send = freshSend();
      if (!app.contactsLoaded) loadContacts().then(() => { if (app.screen === 'send') render(); }).catch((failure) => handleUnexpected(failure));
    }
  }

  function onHashChange() {
    const hash = (location.hash || '').replace(/^#\/?/, '');
    if (!SCREENS.includes(hash) || hash === app.screen) return;
    app.screen = hash;
    onEnterScreen(hash);
    render();
  }

  /* ------------------------------------------------------------------ */
  /* Sync and auto-lock tick                                             */
  /* ------------------------------------------------------------------ */

  async function syncNow(manual) {
    if (!app.state || !app.state.unlocked) return;
    if (app.sync.status === 'syncing') return;
    app.sync.status = 'syncing';
    app.sync.error = null;
    if (manual || app.screen === 'dashboard' || app.screen === 'history') render();
    try {
      const data = await api('/api/sync', { method: 'POST', body: {} });
      setState(data.state);
      app.balance = data.balance || null;
      app.height = data.height !== undefined ? data.height : null;
      app.history = data.history || [];
      app.lastSyncAt = Date.now();
      app.sync.status = 'ok';
    } catch (failure) {
      if (handleAuthError(failure)) return;
      app.sync.status = 'error';
      app.sync.error = friendlyError(failure, 'sync');
    }
    if (manual || app.screen === 'dashboard' || app.screen === 'history') render();
  }

  function handleLockedByServer() {
    clearSensitive();
    resetWalletData();
    app.autoLocked = true;
    app.onboarding = null;
    render();
  }

  async function onTick() {
    if (!app.state || !app.state.unlocked || app.tickBusy || app.bootError) return;
    if (app.onboarding) return;
    app.tickBusy = true;
    try {
      const data = await api('/api/tick', { method: 'POST', body: {} });
      const state = data.state;
      if (!state || !state.unlocked) {
        handleLockedByServer();
        return;
      }
      const languageChanged = state.settings.language !== app.lang;
      app.state = state;
      app.stateAt = Date.now();
      applyTheme();
      if (languageChanged) {
        try { await refreshCatalog(state.settings.language); } catch (notAvailable) { /* keep current catalog */ }
        render();
      } else {
        updateCountdown();
      }
    } catch (failure) {
      if (failure.code === 'unauthorized') {
        app.bootError = failure.message || t('common.error');
        render();
      } else if (failure.code === 'locked' || failure.code === 'no_active_wallet') {
        handleLockedByServer();
      }
      /* network errors: the lock tick is best effort; the next action retries. */
    } finally {
      app.tickBusy = false;
    }
  }

  function formatDuration(totalSeconds) {
    const total = Math.max(0, Math.floor(Number(totalSeconds) || 0));
    const hours = Math.floor(total / 3600);
    const minutes = Math.floor((total % 3600) / 60);
    const seconds = total % 60;
    const mm = String(minutes).padStart(2, '0');
    const ss = String(seconds).padStart(2, '0');
    return hours > 0 ? hours + ':' + mm + ':' + ss : mm + ':' + ss;
  }

  function updateCountdown() {
    const nodes = document.querySelectorAll('[data-countdown]');
    if (!nodes.length) return;
    const state = app.state;
    let text = '--:--';
    if (state && state.unlocked && state.autolock_remaining_secs !== null && state.autolock_remaining_secs !== undefined) {
      const elapsed = Math.floor((Date.now() - app.stateAt) / 1000);
      text = formatDuration(Number(state.autolock_remaining_secs) - elapsed);
    }
    nodes.forEach((node) => { node.textContent = text; });
  }

  /* ------------------------------------------------------------------ */
  /* Password strength                                                   */
  /* ------------------------------------------------------------------ */

  function scheduleStrength(password, targetId) {
    window.clearTimeout(app.strength.timer);
    const seq = app.strength.seq + 1;
    app.strength.seq = seq;
    app.strength.target = targetId;
    if (!password) {
      app.strength.score = null;
      app.strength.feedback = [];
      updateStrengthUI();
      return;
    }
    app.strength.timer = window.setTimeout(() => {
      checkStrength(password, targetId, seq).catch(() => { /* advisory only */ });
    }, 220);
  }

  async function checkStrength(password, targetId, seq) {
    let data = null;
    try {
      data = await api('/api/password/strength', { method: 'POST', body: { password: password } });
    } catch (failure) {
      if (failure.code === 'unauthorized') handleAuthError(failure);
      return;
    }
    if (seq !== app.strength.seq) return;
    app.strength.score = Number(data.score) || 0;
    app.strength.label = data.label || '';
    app.strength.feedback = Array.isArray(data.feedback) ? data.feedback : [];
    app.strength.valid = !!data.valid;
    app.strength.error = data.error || null;
    app.strength.target = targetId;
    updateStrengthUI();
  }

  function updateStrengthUI() {
    const strength = app.strength;
    if (!strength.target) return;
    const box = document.getElementById(strength.target);
    if (!box) return;
    if (strength.score === null || strength.score === undefined) { box.innerHTML = ''; return; }
    const score = Math.max(0, Math.min(4, Number(strength.score) || 0));
    let bars = '';
    for (let i = 0; i < 4; i++) bars += '<span class="meter-bar' + (i < score ? ' on score-' + score : '') + '"></span>';
    let html = '<div class="meter">' + bars + '<span class="meter-text">' + esc(t('onboarding.password_strength')) + ' · ' + score + '/4</span></div>';
    if (score <= 1) html += '<p class="hint">' + e('lock.weak') + '</p>';
    if (strength.feedback && strength.feedback.length) {
      html += '<ul class="meter-feedback">' + strength.feedback.map((line) => '<li>' + esc(localizeAdvisory(String(line))) + '</li>').join('') + '</ul>';
    }
    box.innerHTML = html;
  }

  /* ------------------------------------------------------------------ */
  /* Wallet-scoped data loaders                                          */
  /* ------------------------------------------------------------------ */

  async function loadAddresses() {
    try {
      const data = await api('/api/addresses');
      if (data.state) setState(data.state);
      app.addresses = data.addresses || [];
      app.currentAddress = data.current || app.addresses.find((a) => a.is_current) || app.addresses[app.addresses.length - 1] || null;
      app.addressesLoaded = true;
      return true;
    } catch (failure) {
      if (handleAuthError(failure)) return false;
      app.receive.error = friendlyError(failure, 'receive');
      return false;
    }
  }

  async function loadQr(showBusy) {
    if (!app.currentAddress) return;
    const receive = app.receive;
    receive.error = null;
    if (showBusy) { receive.loading = true; render(); }
    try {
      let path = '/api/qr?address=' + encodeURIComponent(app.currentAddress.address);
      const amount = String(receive.amount || '').trim();
      if (amount !== '') path += '&amount=' + encodeURIComponent(amount);
      const data = await api(path);
      receive.qr = data;
      receive.error = null;
      receive.loading = false;
    } catch (failure) {
      receive.qr = null;
      receive.loading = false;
      if (handleAuthError(failure)) return;
      receive.error = friendlyError(failure, 'receive');
    }
    render();
  }

  async function createSubaddress() {
    if (app.addressesBusy) return;
    app.addressesBusy = true;
    render();
    try {
      const data = await api('/api/address/new', { method: 'POST', body: {} });
      setState(data.state);
      app.addresses = data.addresses || [];
      app.addressesLoaded = true;
      app.currentAddress = data.address || app.addresses.find((a) => a.is_current) || null;
      app.addressesBusy = false;
      app.receive = freshReceive();
      if (app.screen === 'receive') await loadQr(false); else render();
    } catch (failure) {
      app.addressesBusy = false;
      if (handleAuthError(failure)) return;
      app.receive.error = friendlyError(failure, 'receive');
      render();
    }
  }

  async function loadContacts() {
    try {
      const data = await api('/api/contacts');
      app.contacts = data.contacts || [];
      app.contactsLoaded = true;
      return true;
    } catch (failure) {
      if (handleAuthError(failure)) return false;
      toast(friendlyError(failure, 'contact'), 'error');
      return false;
    }
  }

  /* ------------------------------------------------------------------ */
  /* Form submit handlers                                                */
  /* ------------------------------------------------------------------ */

  async function submitLockForm() {
    const lock = app.lock;
    if (lock.busy) return;
    const wallets = (app.state && app.state.wallets) || [];
    let name = lock.name;
    if (!wallets.some((w) => w.name === name)) {
      name = app.state.current_wallet || (wallets[0] && wallets[0].name) || '';
    }
    lock.errors = {};
    lock.formError = null;
    if (!name) { lock.formError = t('onboarding.no_wallets'); render(); return; }
    lock.busy = true;
    render();
    try {
      const data = await api('/api/wallets/unlock', { method: 'POST', body: { name: name, password: lock.password } });
      setState(data.state);
      resetWalletData();
      app.lock = freshLock();
      app.autoLocked = false;
      app.lastSyncAt = 0;
      app.pendingBackup = readPendingBackup();
      if (app.pendingBackup && app.pendingBackup !== data.state.active_wallet) clearPendingBackup();
      if (app.pendingBackup) { render(); } else { navigate('dashboard'); }
    } catch (failure) {
      lock.busy = false;
      lock.password = '';
      if (handleAuthError(failure)) return;
      if (failure.field === 'password' || failure.code === 'invalid_password') lock.errors.password = friendlyError(failure, 'lock');
      else lock.formError = friendlyError(failure, 'lock');
      render();
    }
  }

  async function submitOnboardingCreate() {
    const onboard = app.onboard;
    if (onboard.busy) return;
    onboard.errors = {};
    onboard.formError = null;
    if (onboard.password !== onboard.password2) {
      onboard.errors.password2 = t('onboarding.mismatch');
      render();
      return;
    }
    onboard.busy = true;
    render();
    try {
      const data = await api('/api/wallets/create', { method: 'POST', body: { name: onboard.name.trim(), password: onboard.password } });
      setState(data.state);
      resetWalletData();
      app.autoLocked = false;
      setPendingBackup(data.wallet.name);
      app.onboarding = null;
      app.onboard = freshOnboard();
      app.seedGate = freshSeedGate();
      render();
      await sendDevnetFaucetIfStarted();
    } catch (failure) {
      onboard.busy = false;
      if (handleAuthError(failure)) return;
      if (failure.field && ['name', 'password'].includes(failure.field)) onboard.errors[failure.field] = friendlyError(failure, 'onboarding');
      else onboard.formError = friendlyError(failure, 'onboarding');
      render();
    }
  }

  async function submitOnboardingRestore() {
    const onboard = app.onboard;
    if (onboard.busy) return;
    onboard.errors = {};
    onboard.formError = null;
    if (onboard.password !== onboard.password2) {
      onboard.errors.password2 = t('onboarding.mismatch');
      render();
      return;
    }
    const rawStart = String(onboard.start_height === '' || onboard.start_height === null || onboard.start_height === undefined ? '0' : onboard.start_height).trim();
    const startHeight = Number(rawStart === '' ? '0' : rawStart);
    if (!Number.isInteger(startHeight) || startHeight < 0) {
      onboard.errors.start_height = t('onboarding.start_height_help');
      render();
      return;
    }
    onboard.busy = true;
    render();
    try {
      const data = await api('/api/wallets/restore', {
        method: 'POST',
        body: { name: onboard.name.trim(), phrase: onboard.phrase, passphrase: onboard.passphrase, start_height: startHeight, password: onboard.password }
      });
      setState(data.state);
      resetWalletData();
      app.autoLocked = false;
      app.onboarding = null;
      app.onboard = freshOnboard();
      if (app.pendingBackup && app.pendingBackup !== data.state.active_wallet) clearPendingBackup();
      navigate('dashboard');
      toast(t('wallet.restored'), 'success');
      await sendDevnetFaucetIfStarted();
    } catch (failure) {
      onboard.busy = false;
      if (handleAuthError(failure)) return;
      if (failure.field && ['name', 'password', 'mnemonic', 'passphrase', 'start_height', 'gap'].includes(failure.field)) onboard.errors[failure.field] = friendlyError(failure, 'onboarding');
      else onboard.formError = friendlyError(failure, 'onboarding');
      render();
    }
  }

  async function submitOnboardingImport() {
    const onboard = app.onboard;
    if (onboard.busy) return;
    onboard.errors = {};
    onboard.formError = null;
    if (onboard.import_password !== onboard.import_password2) {
      onboard.errors.import_password2 = t('onboarding.mismatch');
      render();
      return;
    }
    onboard.busy = true;
    render();
    try {
      const data = await api('/api/wallets/import', {
        method: 'POST',
        body: { name: onboard.name.trim(), backup: onboard.backup_text, backup_password: onboard.backup_password, password: onboard.import_password }
      });
      setState(data.state);
      resetWalletData();
      app.autoLocked = false;
      app.onboarding = null;
      app.onboard = freshOnboard();
      if (app.pendingBackup && app.pendingBackup !== data.state.active_wallet) clearPendingBackup();
      navigate('dashboard');
      toast(t('backup.restored'), 'success');
      await sendDevnetFaucetIfStarted();
    } catch (failure) {
      onboard.busy = false;
      if (handleAuthError(failure)) return;
      if (failure.field && ['name', 'backup', 'backup_password', 'password'].includes(failure.field)) onboard.errors[failure.field] = friendlyError(failure, 'onboarding');
      else onboard.formError = friendlyError(failure, 'onboarding');
      render();
    }
  }

  async function submitSeedGateForm() {
    const gate = app.seedGate;
    if (gate.busy) return;
    gate.errors = {};
    gate.formError = null;
    gate.busy = true;
    render();
    try {
      const data = await api('/api/seed/export', { method: 'POST', body: { password: gate.password, confirm: gate.confirm } });
      gate.busy = false;
      gate.revealed = true;
      gate.saved = false;
      gate.password = '';
      gate.confirm = '';
      gate.seed = { mnemonic: data.mnemonic || '', warning: data.warning || '' };
      render();
    } catch (failure) {
      gate.busy = false;
      if (handleAuthError(failure)) return;
      if (failure.field && ['password', 'confirm'].includes(failure.field)) gate.errors[failure.field] = friendlyError(failure, 'seed');
      else gate.formError = friendlyError(failure, 'seed');
      render();
    }
  }

  function continueAfterSeed() {
    const gate = app.seedGate;
    if (!gate.revealed || !gate.seed || !gate.seed.mnemonic || !gate.saved) return;
    clearPendingBackup();
    app.seedGate = freshSeedGate();
    app.lastSyncAt = 0;
    navigate('dashboard');
    toast(t('wallet.created'), 'success');
  }

  async function applySendUri() {
    const send = app.send;
    if (send.busy) return;
    send.errors = {};
    send.formError = null;
    const raw = String(send.uri || '').trim();
    if (!raw) { send.errors.uri = t('send.scan_uri'); render(); return; }
    send.busy = true;
    render();
    try {
      const data = await api('/api/qr?uri=' + encodeURIComponent(raw));
      const payment = data.payment || {};
      send.address = payment.address || '';
      send.amount = payment.amount_kst || '';
      send.busy = false;
      send.errors = {};
      render();
    } catch (failure) {
      send.busy = false;
      if (handleAuthError(failure)) return;
      send.errors.uri = friendlyError(failure, 'send');
      render();
    }
  }

  async function submitSendForm() {
    const send = app.send;
    if (send.busy) return;
    send.errors = {};
    send.formError = null;
    send.busy = true;
    render();
    try {
      const body = { address: send.address, amount: send.amount };
      if (String(send.fee || '').trim() !== '') body.fee = send.fee;
      const data = await api('/api/send/validate', { method: 'POST', body: body });
      setState(data.state);
      send.busy = false;
      send.quote = data.quote;
      send.stage = 'review';
      send.confirm = '';
      send.errors = {};
      send.formError = null;
      render();
    } catch (failure) {
      send.busy = false;
      if (handleAuthError(failure)) return;
      if (failure.field && ['address', 'amount', 'fee'].includes(failure.field)) send.errors[failure.field] = friendlyError(failure, 'send');
      else send.formError = friendlyError(failure, 'send');
      render();
    }
  }

  async function confirmSendForm() {
    const send = app.send;
    if (send.busy) return;
    send.errors = {};
    send.formError = null;
    if (String(send.confirm || '').trim() !== 'SEND') {
      send.errors.confirm = friendlyError({ code: 'confirmation_required' }, 'send');
      render();
      return;
    }
    send.busy = true;
    render();
    try {
      const body = { address: send.address, amount: send.amount, confirm: send.confirm };
      if (String(send.fee || '').trim() !== '') body.fee = send.fee;
      const data = await api('/api/send', { method: 'POST', body: body });
      setState(data.state);
      app.send = freshSend();
      app.send.stage = 'success';
      app.send.receipt = data.receipt;
      render();
      toast(t('send.success'), 'success');
    } catch (failure) {
      send.busy = false;
      if (handleAuthError(failure)) return;
      if (failure.field === 'confirm') {
        send.errors.confirm = friendlyError(failure, 'send');
      } else if (failure.field && ['address', 'amount', 'fee'].includes(failure.field)) {
        send.errors[failure.field] = friendlyError(failure, 'send');
        send.stage = 'form';
        send.quote = null;
      } else {
        send.formError = friendlyError(failure, 'send');
      }
      render();
    }
  }

  async function submitContactForm() {
    const form = app.contactForm;
    if (!form || form.busy) return;
    form.errors = {};
    form.formError = null;
    form.busy = true;
    render();
    try {
      const editing = form.id !== null && form.id !== undefined;
      const body = { name: form.name, address: form.address, note: form.note };
      if (editing) body.id = form.id;
      const data = await api(editing ? '/api/contacts/edit' : '/api/contacts/add', { method: 'POST', body: body });
      app.contacts = data.contacts || app.contacts;
      app.contactForm = null;
      closeModal();
      render();
      toast(t('contacts.saved'), 'success');
    } catch (failure) {
      form.busy = false;
      if (handleAuthError(failure)) return;
      if (failure.field && ['name', 'address', 'note'].includes(failure.field)) form.errors[failure.field] = friendlyError(failure, 'contact');
      else form.formError = friendlyError(failure, 'contact');
      render();
    }
  }

  async function removeContact(id) {
    try {
      const data = await api('/api/contacts/remove', { method: 'POST', body: { id: id } });
      app.contacts = data.contacts || app.contacts;
      render();
      toast(t('contacts.removed'), 'success');
    } catch (failure) {
      if (handleAuthError(failure)) return;
      toast(friendlyError(failure, 'contact'), 'error');
    }
  }

  async function exportContacts() {
    try {
      const data = await api('/api/contacts/export');
      downloadFile(data.filename || 'kostacon-contacts.json', data.json || '', 'application/json');
      toast(t('common.success'), 'success');
    } catch (failure) {
      if (handleAuthError(failure)) return;
      toast(friendlyError(failure, 'contact'), 'error');
    }
  }

  async function submitContactsImport() {
    const form = app.importForm;
    if (form.busy) return;
    form.report = null;
    form.error = null;
    form.busy = true;
    render();
    try {
      const data = await api('/api/contacts/import', { method: 'POST', body: { json: form.text, mode: form.mode } });
      form.busy = false;
      form.report = data.report || { imported: 0, skipped: 0 };
      app.contacts = data.contacts || app.contacts;
      render();
      toast(t('contacts.imported') + ': ' + form.report.imported, 'success');
    } catch (failure) {
      form.busy = false;
      if (handleAuthError(failure)) return;
      form.error = friendlyError(failure, 'contact');
      render();
    }
  }

  function syncPrefsFromSettings(settings) {
    app.prefs = {
      theme: settings.theme === 'light' ? 'light' : 'dark',
      language: settings.language === 'ru' ? 'ru' : 'en',
      autolock_secs: String(settings.autolock_secs === undefined || settings.autolock_secs === null ? DEFAULT_AUTOLOCK : settings.autolock_secs),
      color: settings.color !== false,
      auto_update: settings.auto_update !== false,
      ui_scale: readUiScale(),
      errors: {},
      formError: null,
      busy: false
    };
  }
  function syncNodeFromSettings(settings) {
    app.node = { url: settings.node_url || '', error: null, busy: false, testBusy: false, test: null };
  }

  async function submitPrefsForm() {
    const prefs = app.prefs;
    if (prefs.busy) return;
    prefs.errors = {};
    prefs.formError = null;
    const raw = String(prefs.autolock_secs === '' || prefs.autolock_secs === null || prefs.autolock_secs === undefined ? '' : prefs.autolock_secs).trim();
    const seconds = raw === '' ? NaN : Number(raw);
    if (!Number.isInteger(seconds) || seconds < 0 || seconds > MAX_AUTOLOCK) {
      prefs.errors.autolock_secs = t('settings.autolock_help');
      render();
      return;
    }
    prefs.busy = true;
    render();
    try {
      const data = await api('/api/settings', { method: 'PATCH', body: { theme: prefs.theme, language: prefs.language, autolock_secs: seconds, color: !!prefs.color, auto_update: !!prefs.auto_update } });
      setState(data.state);
      if (prefs.language !== app.lang) {
        try { await refreshCatalog(prefs.language); } catch (notAvailable) { /* keep current language */ }
      }
      syncPrefsFromSettings(data.settings);
      render();
      toast(t('settings.saved'), 'success');
    } catch (failure) {
      prefs.busy = false;
      if (handleAuthError(failure)) return;
      if (failure.field && ['theme', 'language', 'autolock_secs', 'color', 'auto_update'].includes(failure.field)) prefs.errors[failure.field] = friendlyError(failure, 'settings');
      else prefs.formError = friendlyError(failure, 'settings');
      render();
    }
  }

  async function submitNodeForm() {
    const node = app.node;
    if (node.busy) return;
    node.error = null;
    node.busy = true;
    render();
    try {
      const data = await api('/api/settings', { method: 'PATCH', body: { node_url: String(node.url || '').trim() } });
      setState(data.state);
      node.url = data.settings.node_url;
      node.error = null;
      node.busy = false;
      node.test = null;
      render();
      toast(t('settings.saved'), 'success');
    } catch (failure) {
      node.busy = false;
      if (handleAuthError(failure)) return;
      node.error = friendlyError(failure, 'node');
      render();
    }
  }

  async function testNode() {
    if (app.node.testBusy) return;
    app.node.testBusy = true;
    app.node.test = null;
    render();
    try {
      const data = await api('/api/node/test', { method: 'POST', body: {} });
      app.node.test = data;
    } catch (failure) {
      if (handleAuthError(failure)) return;
      app.node.test = { reachable: false, error: friendlyError(failure, 'node') };
    }
    app.node.testBusy = false;
    render();
  }

  async function resetPrefs() {
    const prefs = app.prefs;
    if (prefs.busy) return;
    prefs.busy = true;
    prefs.errors = {};
    prefs.formError = null;
    render();
    try {
      const data = await api('/api/settings', { method: 'PATCH', body: { theme: 'dark', language: 'en', autolock_secs: DEFAULT_AUTOLOCK, color: true, auto_update: true } });
      setState(data.state);
      try { await refreshCatalog('en'); } catch (notAvailable) { /* keep current language */ }
      syncPrefsFromSettings(data.settings);
      render();
      toast(t('settings.saved'), 'success');
    } catch (failure) {
      prefs.busy = false;
      if (handleAuthError(failure)) return;
      prefs.formError = friendlyError(failure, 'settings');
      render();
    }
  }

  async function submitPasswordForm() {
    const pw = app.pw;
    if (pw.busy) return;
    pw.errors = {};
    pw.formError = null;
    if (pw.next !== pw.next2) {
      pw.errors.new_password2 = t('onboarding.mismatch');
      render();
      return;
    }
    pw.busy = true;
    render();
    try {
      const data = await api('/api/password/change', { method: 'POST', body: { current_password: pw.current, new_password: pw.next } });
      setState(data.state);
      app.pw = freshPw();
      app.strength = freshStrength();
      render();
      toast(t('settings.password_changed'), 'success');
    } catch (failure) {
      pw.busy = false;
      if (handleAuthError(failure)) return;
      if (failure.code === 'invalid_password') { pw.current = ''; pw.errors.current_password = friendlyError(failure, 'password'); }
      else if (failure.field === 'new_password' || failure.field === 'password') pw.errors.new_password = friendlyError(failure, 'password');
      else pw.formError = friendlyError(failure, 'password');
      render();
    }
  }

  async function submitSeedForm() {
    const form = app.seedForm;
    if (form.busy) return;
    form.errors = {};
    form.formError = null;
    form.busy = true;
    render();
    try {
      const data = await api('/api/seed/export', { method: 'POST', body: { password: form.password, confirm: form.confirm } });
      app.seedForm = freshSeedForm();
      app.seed = { mnemonic: data.mnemonic || '', warning: data.warning || '', wallet: data.wallet || '' };
      openModal({ type: 'seed', wide: true });
      render();
    } catch (failure) {
      form.busy = false;
      if (handleAuthError(failure)) return;
      if (failure.field && ['password', 'confirm'].includes(failure.field)) form.errors[failure.field] = friendlyError(failure, 'seed');
      else form.formError = friendlyError(failure, 'seed');
      render();
    }
  }

  async function submitBackupForm() {
    const form = app.backupForm;
    if (form.busy) return;
    form.errors = {};
    form.formError = null;
    if (form.password !== form.password2) {
      form.errors.password2 = t('onboarding.mismatch');
      render();
      return;
    }
    form.busy = true;
    render();
    try {
      const data = await api('/api/backup/export', { method: 'POST', body: { backup_password: form.password } });
      downloadFile(data.filename || 'kostacon-backup.kbackup', data.backup || '', 'application/json');
      app.backupForm = freshBackupForm();
      render();
      toast(t('backup.success'), 'success');
    } catch (failure) {
      form.busy = false;
      if (handleAuthError(failure)) return;
      if (failure.field === 'backup_password') form.errors.password = friendlyError(failure, 'backup');
      else form.formError = friendlyError(failure, 'backup');
      render();
    }
  }

  async function submitForm(kind) {
    switch (kind) {
      case 'lock': return submitLockForm();
      case 'onboarding-create': return submitOnboardingCreate();
      case 'onboarding-restore': return submitOnboardingRestore();
      case 'onboarding-import': return submitOnboardingImport();
      case 'seed-gate': return submitSeedGateForm();
      case 'send': return submitSendForm();
      case 'send-confirm': return confirmSendForm();
      case 'receive-amount': return loadQr(true);
      case 'contact': return submitContactForm();
      case 'contacts-import': return submitContactsImport();
      case 'prefs': return submitPrefsForm();
      case 'node': return submitNodeForm();
      case 'password': return submitPasswordForm();
      case 'seed': return submitSeedForm();
      case 'backup': return submitBackupForm();
      default: return undefined;
    }
  }

  /* ------------------------------------------------------------------ */
  /* Modal handling                                                      */
  /* ------------------------------------------------------------------ */

  function openModal(modal) {
    app.modalOpener = document.activeElement && document.activeElement.focus ? document.activeElement : null;
    app.modal = modal;
    renderModal();
  }

  function closeModal() {
    const modal = app.modal;
    if (!modal) return;
    if (modal.type === 'copy') modal.text = '';
    if (modal.type === 'seed') app.seed = null;
    app.modal = null;
    app.contactForm = null;
    renderModal();
    if (app.modalOpener && document.contains(app.modalOpener)) {
      try { app.modalOpener.focus(); } catch (notAvailable) { /* ignore */ }
    }
    app.modalOpener = null;
  }

  function renderModal() {
    const root = document.getElementById('modal-root');
    if (!root) return;
    const modal = app.modal;
    if (!modal) {
      root.innerHTML = '';
      document.body.classList.remove('modal-open');
      return;
    }
    let body = '';
    if (modal.type === 'contact') body = renderContactModal();
    else if (modal.type === 'confirm') body = renderConfirmModal(modal);
    else if (modal.type === 'copy') body = renderCopyModal(modal);
    else if (modal.type === 'seed') body = renderSeedModal();
    document.body.classList.add('modal-open');
    root.innerHTML = '<div class="modal-overlay" data-action="modal-overlay"><div class="modal' + (modal.wide ? ' modal-wide' : '') + '" role="dialog" aria-modal="true" aria-labelledby="modal-title">' + body + '</div></div>';
    const dialog = root.querySelector('.modal');
    if (dialog) {
      const focusTarget = dialog.querySelector('[data-autofocus]') || dialog.querySelector('button, input, select, textarea');
      if (focusTarget) { try { focusTarget.focus(); } catch (notAvailable) { /* ignore */ } }
    }
  }

  function closeButton() {
    return '<button type="button" class="icon-btn" data-action="modal-close" aria-label="' + e('common.close') + '">' + icon('x') + '</button>';
  }

  function renderConfirmModal(modal) {
    return '<div class="modal-head"><h2 class="modal-title" id="modal-title">' + esc(modal.title) + '</h2>' + closeButton() + '</div>' +
      '<p class="modal-text">' + esc(modal.body) + '</p>' +
      '<div class="modal-actions"><button type="button" class="btn btn-secondary" data-action="modal-close" data-autofocus>' + e('common.cancel') + '</button>' +
      '<button type="button" class="btn ' + (modal.danger ? 'btn-danger' : 'btn-primary') + '" data-action="modal-confirm">' + esc(modal.confirmLabel || t('common.confirm')) + '</button></div>';
  }

  function renderCopyModal(modal) {
    return '<div class="modal-head"><h2 class="modal-title" id="modal-title">' + esc(modal.title) + '</h2>' + closeButton() + '</div>' +
      '<div class="alert alert-warn">' + icon('alert') + '<div>' + esc(modal.warning) + '</div></div>' +
      '<div class="modal-actions"><button type="button" class="btn btn-secondary" data-action="modal-close" data-autofocus>' + e('common.cancel') + '</button>' +
      '<button type="button" class="btn btn-primary" data-action="copy-confirm">' + icon('copy') + e('common.confirm') + '</button></div>';
  }

  function renderSeedModal() {
    const seed = app.seed;
    if (!seed) return '';
    return '<div class="modal-head"><h2 class="modal-title" id="modal-title">' + e('backup.seed_export') + '</h2>' + closeButton() + '</div>' +
      '<div class="alert alert-warn">' + icon('alert') + '<div><strong>' + e('backup.seed_warning') + '</strong></div></div>' +
      seedGrid(seed.mnemonic) +
      '<p class="hint">' + e('backup.seed_done') + '</p>' +
      '<div class="modal-actions"><button type="button" class="btn btn-secondary" data-action="modal-close">' + e('common.close') + '</button>' +
      '<button type="button" class="btn btn-primary" data-action="open-copy" data-copy="seed" data-autofocus>' + icon('copy') + e('backup.copy') + '</button></div>';
  }

  function renderContactModal() {
    const form = app.contactForm;
    if (!form) return '';
    const editing = form.id !== null && form.id !== undefined;
    return '<div class="modal-head"><h2 class="modal-title" id="modal-title">' + e(editing ? 'contacts.edit' : 'contacts.add') + '</h2>' + closeButton() + '</div>' +
      '<form data-form="contact" novalidate>' +
      '<div class="field"><label class="label" for="contact-name">' + e('contacts.name') + '</label><input id="contact-name" class="input" data-field="contactForm.name" value="' + esc(form.name) + '" maxlength="64" autocomplete="off" data-autofocus' + ia(form, 'name') + '>' + err(form, 'name') + '</div>' +
      '<div class="field"><label class="label" for="contact-address">' + e('contacts.address') + '</label><textarea id="contact-address" class="textarea mono" rows="2" data-field="contactForm.address" spellcheck="false" autocomplete="off" autocapitalize="none"' + ia(form, 'address') + '>' + esc(form.address) + '</textarea>' + err(form, 'address') + '</div>' +
      '<div class="field"><label class="label" for="contact-note">' + e('contacts.note') + '</label><input id="contact-note" class="input" data-field="contactForm.note" value="' + esc(form.note) + '" maxlength="256" autocomplete="off"' + ia(form, 'note') + '>' + err(form, 'note') + '</div>' +
      formErr(form) +
      '<div class="modal-actions"><button type="button" class="btn btn-secondary" data-action="modal-close">' + e('common.cancel') + '</button>' +
      '<button type="submit" class="btn btn-primary"' + (form.busy ? ' disabled' : '') + '>' + (form.busy ? '<span class="spinner spinner-sm"></span>' : icon('check')) + e('common.save') + '</button></div>' +
      '</form>';
  }

  async function runModalConfirm() {
    const modal = app.modal;
    if (!modal || modal.type !== 'confirm') return;
    const confirmAction = modal.confirmAction;
    closeModal();
    if (confirmAction && confirmAction.kind === 'contact-remove') await removeContact(confirmAction.id);
  }

  function openContactModal(id) {
    let contact = null;
    if (id !== null && id !== undefined) {
      contact = app.contacts.find((item) => String(item.id) === String(id)) || null;
      if (!contact) { toast(t('common.error'), 'error'); return; }
    }
    app.contactForm = {
      id: contact ? contact.id : null,
      name: contact ? contact.name : '',
      address: contact ? contact.address : '',
      note: contact ? contact.note : '',
      errors: {}, formError: null, busy: false
    };
    openModal({ type: 'contact' });
  }

  function openContactRemove(id) {
    const contact = app.contacts.find((item) => String(item.id) === String(id));
    if (!contact) { toast(t('common.error'), 'error'); return; }
    openModal({
      type: 'confirm',
      title: t('contacts.remove'),
      body: t('contacts.confirm_remove') + ' ' + contact.name + ' — ' + contact.address,
      confirmLabel: t('contacts.remove'),
      danger: true,
      confirmAction: { kind: 'contact-remove', id: contact.id }
    });
  }

  /* ------------------------------------------------------------------ */
  /* Rendering                                                           */
  /* ------------------------------------------------------------------ */

  function render() {
    applyStaticI18n();
    const root = document.getElementById('app');
    if (!root) return;
    // The boot placeholder centres a spinner; once rendering starts the SPA
    // manages its own layout.
    root.classList.remove('app-boot');
    if (app.bootError) { root.innerHTML = renderBootError(); renderModal(); return; }
    if (!app.state) { root.innerHTML = renderBootLoading(); renderModal(); return; }
    if (app.onboarding) { root.innerHTML = renderOnboarding(); afterRender(); renderModal(); return; }
    if (app.state.wallets.length === 0) { app.onboarding = 'welcome'; root.innerHTML = renderOnboarding(); afterRender(); renderModal(); return; }
    if (!app.state.unlocked) { root.innerHTML = renderLock(); afterRender(); renderModal(); return; }
    if (app.pendingBackup && app.pendingBackup === app.state.active_wallet) { root.innerHTML = renderSeedGate(); afterRender(); renderModal(); return; }
    root.innerHTML = renderShell();
    afterRender();
    renderModal();
  }

  function renderBootLoading() {
    return '<div class="boot-wrap"><div class="boot-card"><span class="spinner spinner-lg" aria-hidden="true"></span><span>' + e('common.loading') + '</span></div></div>';
  }

  function renderBootError() {
    return '<div class="center-wrap"><div class="card boot-error">' + logo('logo-lg') +
      '<h1>' + e('common.error') + '</h1><p>' + esc(app.bootError) + '</p>' +
      '<button type="button" class="btn btn-primary" data-action="boot-reload">' + icon('refresh') + e('common.refresh') + '</button></div></div>';
  }

  function afterRender() {
    if (app.onboarding) {
      updateStrengthUI();
      if (app.onboarding === 'welcome' && !app.devnet.checked && !app.devnet.busy && !app.devnet.reachable) {
        checkNodeForOnboarding();
      }
      return;
    }
    if (app.state && app.state.unlocked && !(app.pendingBackup && app.pendingBackup === app.state.active_wallet)) {
      if (app.screen === 'receive' && app.receive.qr) drawQr(app.receive.qr);
      if (app.screen === 'settings') updateStrengthUI();
    }
    updateCountdown();
  }

  function seedGrid(mnemonic) {
    const words = String(mnemonic || '').trim().split(/\s+/).filter(Boolean);
    if (!words.length) return '<p class="field-error">' + icon('alert') + '<span>' + e('generate.missing') + '</span></p>';
    return '<ol class="seed-grid">' + words.map((word, index) => '<li class="seed-word"><span class="seed-n">' + (index + 1) + '</span><span class="seed-w">' + esc(word) + '</span></li>').join('') + '</ol>';
  }

  /* ---------- onboarding ---------- */

  function renderOnboarding() {
    if (app.onboarding === 'welcome') return renderOnboardingWelcome();
    if (app.onboarding === 'create') return renderOnboardingCreate();
    if (app.onboarding === 'restore') return renderOnboardingRestore();
    if (app.onboarding === 'import') return renderOnboardingImport();
    app.onboarding = 'welcome';
    return renderOnboardingWelcome();
  }

  function backLink() {
    return '<button type="button" class="btn btn-ghost back-btn" data-action="onboarding-back">' + icon('chevronLeft') + e('common.back') + '</button>';
  }

  function devnetOnboardingBanner() {
    const d = app.devnet;
    const connectBtn = '<button type="button" class="btn btn-secondary" data-action="onboarding-connect"' + (d.connectBusy ? ' disabled' : '') + '>' + (d.connectBusy ? '<span class="spinner spinner-sm"></span>' : icon('globe')) + e('onboarding.connect_button') + '</button>';
    if (d.error) {
      return '<div class="alert alert-warn">' + icon('alert') + '<div><strong>' + e('onboarding.devnet_error') + '</strong><p>' + esc(d.error) + '</p>' +
        '<div class="form-actions">' +
        '<button type="button" class="btn btn-secondary btn-sm" data-action="onboarding-devnet"' + (d.busy ? ' disabled' : '') + '>' + (d.busy ? '<span class="spinner spinner-sm"></span>' : '') + e('onboarding.devnet_retry') + '</button>' +
        connectBtn + '</div></div></div>';
    }
    if (d.reachable === false && !d.busy) {
      return '<div class="card devnet-card"><h2>' + e('onboarding.devnet_title') + '</h2><p>' + e('onboarding.devnet_help') + '</p>' +
        '<div class="form-actions">' +
        '<button type="button" class="btn btn-primary" data-action="onboarding-devnet">' + icon('play') + e('onboarding.devnet_button') + '</button>' +
        connectBtn + '</div>' +
        '<p class="hint">' + e('onboarding.connect_help') + '</p></div>';
    }
    if (d.busy) {
      return '<div class="card devnet-card"><span class="spinner spinner-sm"></span> ' + e('onboarding.devnet_starting') + '</div>';
    }
    if (d.reachable === true) {
      return '<div class="card devnet-card"><h2>' + e('onboarding.connect_title') + '</h2>' +
        '<p class="ok-text"><span class="status-dot on"></span>' + e('onboarding.node_connected') + '</p></div>';
    }
    return '';
  }

  function renderOnboardingWelcome() {
    const hasWallets = app.state && app.state.wallets && app.state.wallets.length > 0;
    const option = (mode, ico, titleKey, helpKey) =>
      '<button type="button" class="card option-card" data-action="onboarding-open" data-mode="' + mode + '">' +
      '<span class="option-icon">' + icon(ico) + '</span>' +
      '<h2>' + e(titleKey) + '</h2><p>' + e(helpKey) + '</p>' +
      '<span class="option-cta">' + e('common.next') + icon('arrowRight') + '</span></button>';
    return '<div class="center-wrap"><div class="onboard">' +
      '<div class="hero">' + logo('logo-lg') +
      '<h1>' + e('onboarding.welcome') + '</h1><p>' + e('onboarding.subtitle') + '</p>' +
      '<span class="pill pill-warn">' + e('app.testnet') + '</span></div>' +
      devnetOnboardingBanner() +
      '<div class="option-grid">' +
      option('create', 'plus', 'onboarding.create', 'onboarding.create_help') +
      option('restore', 'key', 'onboarding.restore', 'onboarding.restore_help') +
      option('import', 'upload', 'onboarding.import_backup', 'onboarding.import_help') +
      '</div>' +
      (hasWallets ? '<div class="center-actions"><button type="button" class="btn btn-secondary" data-action="onboarding-back">' + icon('chevronLeft') + e('wallet.select') + '</button></div>' : '') +
      '<p class="auth-foot">' + icon('shield') + '<span>' + e('web.local_only') + '</span></p>' +
      '</div></div>';
  }

  async function checkNodeForOnboarding() {
    if (app.devnet.checked || app.devnet.busy) return;
    app.devnet.checked = true;
    try {
      const data = await api('/api/node/test', { method: 'POST', body: {} });
      app.devnet.reachable = !!data.reachable;
    } catch (failure) {
      app.devnet.reachable = false;
    }
    if (app.onboarding === 'welcome') render();
  }

  async function connectExistingNode() {
    const d = app.devnet;
    if (d.connectBusy) return;
    d.connectBusy = true;
    d.error = null;
    render();
    try {
      const data = await api('/api/node/test', { method: 'POST', body: {} });
      d.connectBusy = false;
      d.checked = true;
      if (data.reachable) {
        d.reachable = true;
        toast(t('onboarding.node_connected'), 'success');
      } else {
        d.reachable = false;
        d.error = friendlyError({ code: 'network', message: data.error || t('node.not_running') }, 'node');
      }
    } catch (failure) {
      d.connectBusy = false;
      d.error = friendlyError(failure, 'node');
    }
    if (app.onboarding === 'welcome') render();
  }

  async function claimFaucet() {
    if (app.faucetBusy) return;
    app.faucetBusy = true;
    render();
    try {
      await api('/api/devnet/faucet', { method: 'POST', body: { amount: '10' } });
      app.faucetBusy = false;
      toast(t('dashboard.faucet_sent'), 'success');
      await syncNow(true);
    } catch (failure) {
      app.faucetBusy = false;
      toast(friendlyError(failure, 'node'), 'error');
      render();
    }
  }

  async function startLocalDevnetFromOnboarding() {
    const d = app.devnet;
    if (d.busy) return;
    d.busy = true;
    d.error = null;
    render();
    try {
      const data = await api('/api/devnet/up', { method: 'POST', body: {} });
      d.data = data;
      d.started = true;
      d.reachable = true;
      d.checked = true;
      d.busy = false;
      try { const state = await api('/api/state'); setState(state); } catch (ignored) { /* state refreshes on next action */ }
      toast(t('onboarding.devnet_started'), 'success');
    } catch (failure) {
      d.busy = false;
      d.error = friendlyError(failure, 'node');
    }
    if (app.onboarding === 'welcome') render();
  }

  async function sendDevnetFaucetIfStarted() {
    if (!app.devnet.started) return;
    try {
      await api('/api/devnet/faucet', { method: 'POST', body: { amount: '10' } });
      toast(t('onboarding.devnet_faucet_sent'), 'success');
    } catch (failure) {
      try { toast(friendlyError(failure, 'node'), 'error'); } catch (ignored) { /* ignore */ }
    }
  }

  function renderOnboardingCreate() {
    const form = app.onboard;
    return '<div class="center-wrap"><div class="onboard narrow"><div class="card form-card">' +
      '<div class="form-head">' + backLink() + '<div><h1>' + e('onboarding.create') + '</h1><p>' + e('onboarding.create_help') + '</p></div></div>' +
      '<form data-form="onboarding-create" novalidate>' +
      '<div class="field"><label class="label" for="onboard-name">' + e('onboarding.name') + '</label>' +
      '<input id="onboard-name" class="input" data-field="onboard.name" value="' + esc(form.name) + '" maxlength="32" autocomplete="off" spellcheck="false" autocapitalize="none" placeholder="main"' + (form.errors.name ? ' aria-invalid="true"' : '') + '>' +
      '<p class="hint">' + e('onboarding.name_help') + '</p>' + err(form, 'name') + '</div>' +
      '<div class="field"><label class="label" for="onboard-password">' + e('onboarding.password') + '</label>' +
      '<div class="input-wrap"><input id="onboard-password" class="input" type="password" data-field="onboard.password" data-strength-target="onboard-strength" value="' + esc(form.password) + '" autocomplete="new-password"' + (form.errors.password ? ' aria-invalid="true"' : '') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="onboard-password" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' +
      '<div class="strength" id="onboard-strength" aria-live="polite"></div>' +
      '<p class="hint">' + e('onboarding.password_hint') + '</p>' + err(form, 'password') + '</div>' +
      '<div class="field"><label class="label" for="onboard-password2">' + e('onboarding.password_confirm') + '</label>' +
      '<div class="input-wrap"><input id="onboard-password2" class="input" type="password" data-field="onboard.password2" value="' + esc(form.password2) + '" autocomplete="new-password"' + (form.errors.password2 ? ' aria-invalid="true"' : '') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="onboard-password2" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' + err(form, 'password2') + '</div>' +
      '<div class="alert alert-warn">' + icon('alert') + '<div>' + e('onboarding.seed_intro') + '</div></div>' +
      formErr(form) +
      '<div class="form-actions"><button type="button" class="btn btn-secondary" data-action="onboarding-back">' + icon('chevronLeft') + e('common.back') + '</button>' +
      '<button type="submit" class="btn btn-primary"' + (form.busy ? ' disabled' : '') + '>' + (form.busy ? '<span class="spinner spinner-sm"></span>' : icon('key')) + e('onboarding.create') + '</button></div>' +
      '</form></div></div></div>';
  }

  function renderOnboardingRestore() {
    const form = app.onboard;
    return '<div class="center-wrap"><div class="onboard narrow"><div class="card form-card">' +
      '<div class="form-head">' + backLink() + '<div><h1>' + e('onboarding.restore') + '</h1><p>' + e('onboarding.restore_help') + '</p></div></div>' +
      '<form data-form="onboarding-restore" novalidate>' +
      '<div class="field"><label class="label" for="onboard-name">' + e('onboarding.name') + '</label>' +
      '<input id="onboard-name" class="input" data-field="onboard.name" value="' + esc(form.name) + '" maxlength="32" autocomplete="off" spellcheck="false" autocapitalize="none"' + (form.errors.name ? ' aria-invalid="true"' : '') + '>' +
      '<p class="hint">' + e('onboarding.name_help') + '</p>' + err(form, 'name') + '</div>' +
      '<div class="field"><label class="label" for="onboard-phrase">' + e('onboarding.mnemonic') + '</label>' +
      '<textarea id="onboard-phrase" class="textarea mono" rows="4" data-field="onboard.phrase" spellcheck="false" autocomplete="off" autocapitalize="none" placeholder="' + e('onboarding.mnemonic') + '"' + (form.errors.mnemonic ? ' aria-invalid="true"' : '') + '>' + esc(form.phrase) + '</textarea>' +
      err(form, 'mnemonic') + '</div>' +
      '<div class="form-grid">' +
      '<div class="field"><label class="label" for="onboard-start">' + e('onboarding.start_height') + '</label>' +
      '<input id="onboard-start" class="input mono" inputmode="numeric" data-field="onboard.start_height" value="' + esc(form.start_height) + '" autocomplete="off"' + (form.errors.start_height ? ' aria-invalid="true"' : '') + '>' +
      '<p class="hint">' + e('onboarding.start_height_help') + '</p>' + err(form, 'start_height') + '</div>' +
      '<div class="field"><label class="label" for="onboard-passphrase">' + e('onboarding.passphrase') + '</label>' +
      '<input id="onboard-passphrase" class="input" type="password" data-field="onboard.passphrase" value="' + esc(form.passphrase) + '" autocomplete="off">' + err(form, 'passphrase') + '</div>' +
      '</div>' +
      '<div class="field"><label class="label" for="onboard-password">' + e('onboarding.password') + '</label>' +
      '<div class="input-wrap"><input id="onboard-password" class="input" type="password" data-field="onboard.password" data-strength-target="onboard-strength" value="' + esc(form.password) + '" autocomplete="new-password"' + (form.errors.password ? ' aria-invalid="true"' : '') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="onboard-password" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' +
      '<div class="strength" id="onboard-strength" aria-live="polite"></div><p class="hint">' + e('onboarding.password_hint') + '</p>' + err(form, 'password') + '</div>' +
      '<div class="field"><label class="label" for="onboard-password2">' + e('onboarding.password_confirm') + '</label>' +
      '<div class="input-wrap"><input id="onboard-password2" class="input" type="password" data-field="onboard.password2" value="' + esc(form.password2) + '" autocomplete="new-password"' + (form.errors.password2 ? ' aria-invalid="true"' : '') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="onboard-password2" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' + err(form, 'password2') + '</div>' +
      formErr(form) +
      '<div class="form-actions"><button type="button" class="btn btn-secondary" data-action="onboarding-back">' + icon('chevronLeft') + e('common.back') + '</button>' +
      '<button type="submit" class="btn btn-primary"' + (form.busy ? ' disabled' : '') + '>' + (form.busy ? '<span class="spinner spinner-sm"></span>' : icon('download')) + e('onboarding.restore') + '</button></div>' +
      '</form></div></div></div>';
  }

  function renderOnboardingImport() {
    const form = app.onboard;
    return '<div class="center-wrap"><div class="onboard narrow"><div class="card form-card">' +
      '<div class="form-head">' + backLink() + '<div><h1>' + e('onboarding.import_backup') + '</h1><p>' + e('onboarding.import_help') + '</p></div></div>' +
      '<form data-form="onboarding-import" novalidate>' +
      '<div class="field"><label class="label" for="onboard-name">' + e('onboarding.name') + '</label>' +
      '<input id="onboard-name" class="input" data-field="onboard.name" value="' + esc(form.name) + '" maxlength="32" autocomplete="off" spellcheck="false" autocapitalize="none"' + (form.errors.name ? ' aria-invalid="true"' : '') + '>' +
      '<p class="hint">' + e('onboarding.name_help') + '</p>' + err(form, 'name') + '</div>' +
      '<div class="field"><label class="label" for="onboard-backup-file">' + e('onboarding.backup_file') + '</label>' +
      '<input id="onboard-backup-file" type="file" accept=".kbackup,.json,application/json" data-file="backup">' +
      '<span id="onboard-backup-filename" class="file-note"' + (form.backupFileName ? '' : ' hidden') + '>' + esc(form.backupFileName) + '</span></div>' +
      '<div class="field"><label class="label" for="onboard-backup-text">' + e('backup.title') + '</label>' +
      '<textarea id="onboard-backup-text" class="textarea mono" rows="5" data-field="onboard.backup_text" spellcheck="false" autocomplete="off" autocapitalize="none"' + (form.errors.backup ? ' aria-invalid="true"' : '') + '>' + esc(form.backup_text) + '</textarea>' + err(form, 'backup') + '</div>' +
      '<div class="field"><label class="label" for="onboard-backup-password">' + e('backup.password') + '</label>' +
      '<div class="input-wrap"><input id="onboard-backup-password" class="input" type="password" data-field="onboard.backup_password" value="' + esc(form.backup_password) + '" autocomplete="off"' + (form.errors.backup_password ? ' aria-invalid="true"' : '') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="onboard-backup-password" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' + err(form, 'backup_password') + '</div>' +
      '<div class="field"><label class="label" for="onboard-import-password">' + e('onboarding.password') + '</label>' +
      '<div class="input-wrap"><input id="onboard-import-password" class="input" type="password" data-field="onboard.import_password" data-strength-target="onboard-strength" value="' + esc(form.import_password) + '" autocomplete="new-password"' + (form.errors.password ? ' aria-invalid="true"' : '') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="onboard-import-password" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' +
      '<div class="strength" id="onboard-strength" aria-live="polite"></div><p class="hint">' + e('onboarding.password_hint') + '</p>' + err(form, 'password') + '</div>' +
      '<div class="field"><label class="label" for="onboard-import-password2">' + e('onboarding.password_confirm') + '</label>' +
      '<div class="input-wrap"><input id="onboard-import-password2" class="input" type="password" data-field="onboard.import_password2" value="' + esc(form.import_password2) + '" autocomplete="new-password"' + (form.errors.import_password2 ? ' aria-invalid="true"' : '') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="onboard-import-password2" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' + err(form, 'import_password2') + '</div>' +
      '<div class="alert alert-warn">' + icon('alert') + '<div>' + e('backup.warning') + '</div></div>' +
      formErr(form) +
      '<div class="form-actions"><button type="button" class="btn btn-secondary" data-action="onboarding-back">' + icon('chevronLeft') + e('common.back') + '</button>' +
      '<button type="submit" class="btn btn-primary"' + (form.busy ? ' disabled' : '') + '>' + (form.busy ? '<span class="spinner spinner-sm"></span>' : icon('upload')) + e('backup.import') + '</button></div>' +
      '</form></div></div></div>';
  }

  function backOnboarding() {
    app.onboard.errors = {};
    app.onboard.formError = null;
    app.onboard.busy = false;
    if (app.onboarding !== 'welcome' && app.onboarding !== null) {
      app.onboarding = 'welcome';
    } else if (app.state && app.state.wallets && app.state.wallets.length > 0) {
      app.onboarding = null;
    }
    render();
  }

  /* ---------- lock screen ---------- */

  function renderLock() {
    const state = app.state;
    const wallets = state.wallets || [];
    const lock = app.lock;
    let selected = lock.name;
    if (!wallets.some((w) => w.name === selected)) {
      selected = state.current_wallet || state.settings.default_wallet || (wallets[0] && wallets[0].name) || '';
    }
    lock.name = selected;
    const options = wallets.map((w) => '<option value="' + esc(w.name) + '"' + (w.name === selected ? ' selected' : '') + '>' + esc(w.name) + '</option>').join('');
    return '<div class="center-wrap"><div class="card auth-card">' +
      '<div class="auth-head">' + logo('logo-md') + '<h1>' + e('lock.title') + '</h1><p>' + e('lock.enter') + '</p></div>' +
      (app.autoLocked ? '<div class="alert alert-warn">' + icon('alert') + '<div>' + e('lock.auto_locked') + '</div></div>' : '') +
      '<form data-form="lock" novalidate>' +
      (wallets.length > 1 ? '<div class="field"><label class="label" for="lock-wallet">' + e('wallet.select') + '</label><select id="lock-wallet" class="select" data-field="lock.name">' + options + '</select></div>' : '') +
      '<div class="field"><label class="label" for="lock-password">' + e('lock.password') + '</label>' +
      '<div class="input-wrap"><input id="lock-password" class="input" type="password" data-field="lock.password" value="' + esc(lock.password) + '" autocomplete="current-password"' + (lock.errors.password ? ' aria-invalid="true"' : '') + ' data-autofocus>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="lock-password" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' + err(lock, 'password') + '</div>' +
      formErr(lock) +
      '<div class="form-actions"><button type="submit" class="btn btn-primary btn-lg"' + (lock.busy ? ' disabled' : '') + '>' + (lock.busy ? '<span class="spinner spinner-sm"></span>' : icon('unlock')) + e('lock.unlock') + '</button></div>' +
      '</form>' +
      '<div class="auth-alt"><button type="button" class="btn btn-link" data-action="onboarding-open" data-mode="welcome">' + e('web.new_wallet') + '</button></div>' +
      '<p class="auth-foot">' + icon('shield') + '<span>' + e('web.local_only') + '</span></p>' +
      '</div></div>';
  }

  /* ---------- seed backup gate ---------- */

  function renderSeedGate() {
    const gate = app.seedGate;
    const wallet = (app.state && app.state.active_wallet) || '';
    const heading = '<div class="auth-head">' + logo('logo-md') + '<h1>' + e('generate.title') + '</h1><p>' + esc(wallet) + '</p></div>';
    if (gate.revealed && gate.seed) {
      return '<div class="center-wrap"><div class="onboard narrow"><div class="card form-card seed-gate">' +
        heading +
        '<div class="alert alert-warn">' + icon('alert') + '<div><strong>' + e('generate.warning_title') + '</strong><br>' + e('generate.warning_body') + '</div></div>' +
        '<div class="seed-panel">' +
        seedGrid(gate.seed.mnemonic) +
        '<label class="check seed-check"><input type="checkbox" data-field="seedGate.saved"' + (gate.saved ? ' checked' : '') + '><span>' + e('generate.confirm') + '</span></label>' +
        '<div class="form-actions spread"><button type="button" class="btn btn-secondary" data-action="open-copy" data-copy="seed-gate">' + icon('copy') + e('generate.copy') + '</button>' +
        '<button type="button" class="btn btn-primary" data-action="seed-continue" data-seed-continue' + (gate.saved && gate.seed.mnemonic ? '' : ' disabled') + '>' + icon('check') + e('generate.done') + '</button></div>' +
        '</div>' +
        '<p class="auth-foot">' + icon('shield') + '<span>' + e('web.local_only') + '</span></p>' +
        '</div></div></div>';
    }
    return '<div class="center-wrap"><div class="onboard narrow"><div class="card form-card seed-gate">' +
      heading +
      '<div class="alert alert-warn">' + icon('alert') + '<div><strong>' + e('generate.warning_title') + '</strong><br>' + e('generate.warning_body') + '</div></div>' +
      '<p class="modal-text">' + e('onboarding.seed_intro') + '</p>' +
      '<form data-form="seed-gate" novalidate>' +
      '<div class="field"><label class="label" for="seedgate-password">' + e('generate.password_prompt') + '</label>' +
      '<div class="input-wrap"><input id="seedgate-password" class="input" type="password" data-field="seedGate.password" value="' + esc(gate.password) + '" autocomplete="current-password"' + (gate.errors.password ? ' aria-invalid="true"' : '') + ' data-autofocus>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="seedgate-password" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' + err(gate, 'password') + '</div>' +
      '<div class="field"><label class="label" for="seedgate-confirm">' + e('onboarding.seed_confirm_hint') + '</label>' +
      '<input id="seedgate-confirm" class="input mono" data-field="seedGate.confirm" value="' + esc(gate.confirm) + '" placeholder="SHOW SEED" autocomplete="off" spellcheck="false" autocapitalize="characters"' + (gate.errors.confirm ? ' aria-invalid="true"' : '') + '>' +
      '<p class="hint">' + e('onboarding.seed_confirm') + '</p>' + err(gate, 'confirm') + '</div>' +
      formErr(gate) +
      '<div class="form-actions"><button type="submit" class="btn btn-primary btn-lg btn-block"' + (gate.busy ? ' disabled' : '') + '>' + (gate.busy ? '<span class="spinner spinner-sm"></span>' : icon('key')) + e('onboarding.show_seed') + '</button></div>' +
      '</form>' +
      '<p class="auth-foot">' + icon('shield') + '<span>' + e('web.local_only') + '</span></p>' +
      '</div></div></div>';
  }

  /* ---------- app shell ---------- */

  function navItems() {
    const items = [['dashboard', 'nav.dashboard'], ['send', 'nav.send'], ['receive', 'nav.receive'], ['history', 'nav.history'], ['subaddresses', 'nav.subaddresses'], ['contacts', 'nav.contacts'], ['settings', 'nav.settings'], ['help', 'nav.help']];
    return items.map(([id, key]) => {
      const active = app.screen === id;
      return '<button type="button" class="nav-item' + (active ? ' active' : '') + '" data-action="nav" data-screen="' + id + '"' + (active ? ' aria-current="page"' : '') + '>' + icon(id) + '<span>' + e(key) + '</span></button>';
    }).join('');
  }

  function renderTopstrip() {
    const state = app.state;
    const wallet = state.active_wallet || '';
    const countdown = Number(state.settings.autolock_secs) === 0 ? '' :
      '<span class="session-chip" title="' + e('settings.autolock') + '">' + icon('timer') + '<span class="countdown" data-countdown>--:--</span></span>';
    return '<div class="topstrip">' +
      '<div class="tagline">' + icon('shield') + '<span>' + e('app.tagline') + '</span></div>' +
      '<div class="topstrip-right">' +
      '<span class="wallet-chip">' + icon('wallet') + '<strong>' + esc(wallet) + '</strong></span>' +
      countdown +
      '<button type="button" class="icon-btn" data-action="lock-now" title="' + e('lock.lock') + '" aria-label="' + e('lock.lock') + '">' + icon('lock') + '</button>' +
      '</div></div>';
  }

  function renderShell() {
    const wallet = (app.state && app.state.active_wallet) || '';
    return '<div class="layout">' +
      '<aside class="sidebar">' +
      '<div class="brand">' + logo() + '<div class="brand-text"><span class="brand-name">KoStacon</span><span class="brand-sub">' + e('app.title') + '</span></div></div>' +
      '<nav class="nav" aria-label="' + e('app.title') + '">' + navItems() + '</nav>' +
      '<div class="sidebar-bottom">' +
      '<div class="sidebar-wallet"><span class="avatar">' + esc(wallet.slice(0, 2).toUpperCase()) + '</span>' +
      '<div class="sidebar-wallet-info"><span class="small muted">' + e('web.wallet') + '</span><strong>' + esc(wallet) + '</strong></div>' +
      '<span class="pill pill-ok"><span class="dot"></span>' + e('common.unlocked') + '</span></div>' +
      '<p class="sidebar-foot">' + icon('shield') + '<span>' + e('web.local_only') + '</span></p>' +
      '</div></aside>' +
      '<main class="main">' + renderTopstrip() +
      '<div class="main-inner">' + renderScreen() + '</div>' +
      '<footer class="main-foot">' + icon('shield') + '<span>' + e('web.local_only') + '</span></footer>' +
      '</main></div>';
  }

  function renderScreen() {
    switch (app.screen) {
      case 'send': return renderSend();
      case 'receive': return renderReceive();
      case 'history': return renderHistory();
      case 'subaddresses': return renderSubaddresses();
      case 'contacts': return renderContacts();
      case 'settings': return renderSettings();
      case 'help': return renderHelp();
      default: return renderDashboard();
    }
  }

  /* ---------- dashboard ---------- */

  function statBlock(label, value, kind) {
    return '<div class="stat stat-' + kind + '"><span class="stat-label">' + esc(label) + '</span><div class="stat-line"><span class="stat-value mono">' + esc(value) + '</span><span class="stat-unit">KST</span></div></div>';
  }

  function kindLabel(kind) { return kind === 'coinbase' ? t('history.coinbase') : t('history.received'); }
  function statusLabel(kind) {
    if (kind === 'spent') return t('history.spent');
    if (kind === 'immature') return t('history.immature');
    return t('history.confirmed');
  }
  function historyStatus(record) {
    if (record.spent) return { key: 'spent', cls: 'pill-muted' };
    const tip = app.height;
    if (tip !== null && tip !== undefined && Number(record.unlock_height) > Number(tip) + 1) return { key: 'immature', cls: 'pill-warn' };
    return { key: 'confirmed', cls: 'pill-ok' };
  }
  function sortedHistory() {
    return app.history.slice().sort((a, b) => (Number(b.height) - Number(a.height)) || (Number(b.output_index) - Number(a.output_index)));
  }
  function filteredHistory() {
    const list = sortedHistory();
    if (app.historyFilter === 'received') return list.filter((r) => r.kind === 'receive');
    if (app.historyFilter === 'coinbase') return list.filter((r) => r.kind === 'coinbase');
    if (app.historyFilter === 'spent') return list.filter((r) => !!r.spent);
    return list;
  }

  function txRowHtml(record) {
    const status = historyStatus(record);
    const ico = record.kind === 'coinbase' ? 'cube' : 'receive';
    return '<div class="tx-row">' +
      '<span class="tx-ico' + (record.kind === 'coinbase' ? ' coin' : '') + '">' + icon(ico) + '</span>' +
      '<div class="tx-main"><div class="tx-title"><span>' + esc(kindLabel(record.kind)) + '</span><span class="pill ' + status.cls + '">' + esc(statusLabel(status.key)) + '</span></div>' +
      '<div class="tx-id mono" title="' + esc(record.txid) + '">' + esc(shortHash(record.txid)) + '</div></div>' +
      '<div class="tx-right"><span class="tx-amount mono plus">+' + esc(record.amount_kst) + '<span class="unit">KST</span></span>' +
      '<span class="tx-height">#' + esc(String(record.height)) + '</span></div></div>';
  }

  function syncErrorAlert() {
    if (app.sync.status !== 'error') return '';
    return '<div class="alert alert-danger" role="alert" style="margin-bottom:16px">' + icon('alert') +
      '<div><strong>' + e('node.not_running') + '</strong>' + (app.sync.error ? '<div class="test-detail">' + esc(app.sync.error) + '</div>' : '') + '</div>' +
      '<button type="button" class="btn btn-sm btn-secondary" data-action="refresh">' + icon('refresh') + e('common.refresh') + '</button></div>';
  }

  function renderDashboard() {
    const state = app.state;
    const balance = app.balance;
    const syncing = app.sync.status === 'syncing';
    const failed = app.sync.status === 'error';
    const available = balance ? balance.available_kst : (syncing ? '…' : '—');
    const total = balance ? balance.total_kst : (syncing ? '…' : '—');
    const heightText = app.height !== null && app.height !== undefined ? String(app.height) : '—';
    const nodeStatusKey = failed ? 'node.offline' : (syncing && !balance ? 'status.syncing' : 'node.connected');
    const statusText = syncing ? t('node.syncing') : (failed ? t('node.not_running') : t('node.synced'));
    const rows = sortedHistory().slice(0, 5).map(txRowHtml).join('');
    const recent = rows ? '<div class="tx-list">' + rows + '</div>' :
      (syncing && !balance ? loadingRows(3) : emptyState('history', t('dashboard.no_transactions')));
    const refreshBtn = '<button type="button" class="btn btn-secondary"' + (syncing ? ' disabled' : '') + '>' + (syncing ? '<span class="spinner spinner-sm"></span>' : icon('refresh')) + e('common.refresh') + '</button>';
    const gettingStarted = (!app.history || app.history.length === 0) ?
      '<section class="card" style="margin-bottom:16px"><div class="card-head"><h2 class="card-title">' + e('dashboard.getting_started') + '</h2></div>' +
      '<div class="quick-grid">' +
      '<button type="button" class="quick-btn" data-action="nav" data-screen="receive"><span class="quick-ico">' + icon('receive') + '</span><span>' + e('dashboard.step_address') + '</span></button>' +
      '<button type="button" class="quick-btn" data-action="faucet-claim"' + (app.faucetBusy ? ' disabled' : '') + '><span class="quick-ico">' + (app.faucetBusy ? '<span class="spinner spinner-sm"></span>' : icon('download')) + '</span><span>' + e('dashboard.step_faucet') + '</span></button>' +
      '<button type="button" class="quick-btn" data-action="nav" data-screen="send"><span class="quick-ico">' + icon('send') + '</span><span>' + e('dashboard.step_send') + '</span></button>' +
      '</div></section>' : '';
    return screenHead(t('nav.dashboard'), t('web.dashboard_greeting'), refreshBtn) +
      (app.sync.error ? '<div class="alert alert-danger" role="alert" style="margin-bottom:16px">' + icon('alert') + '<div><strong>' + e('node.not_running') + '</strong><div class="test-detail">' + esc(app.sync.error) + '</div></div></div>' : '') +
      '<section class="card balance-card">' +
      '<div class="balance-top"><span class="pill ' + (syncing ? 'pill-warn' : (failed ? 'pill-danger' : 'pill-ok')) + '">' + (syncing ? '<span class="spinner spinner-xs"></span>' + e('status.syncing') : (failed ? e('status.offline') : e('status.ready'))) + '</span></div>' +
      '<div class="balance-label">' + e('dashboard.balance') + '</div>' +
      '<div class="balance-total"><span class="balance-value mono">' + esc(total) + '</span><span class="balance-unit">KST</span></div>' +
      '<div class="stat-grid">' + statBlock(t('dashboard.available'), available, 'available') + statBlock(t('dashboard.immature'), balance ? balance.immature_kst : '—', 'immature') + statBlock(t('dashboard.spent'), balance ? balance.spent_kst : '—', 'spent') + '</div>' +
      '<div class="balance-foot">' + icon('info') + '<span>' + e('web.syncing_hint') + '</span></div>' +
      '</section>' +
      gettingStarted +
      '<div class="dash-grid">' +
      '<section class="card"><div class="card-head"><h2 class="card-title">' + e('web.recent_activity') + '</h2>' +
      '<button type="button" class="btn btn-sm btn-ghost" data-action="nav" data-screen="history">' + e('history.title') + icon('arrowRight') + '</button></div>' + recent + '</section>' +
      '<div class="dash-side">' +
      '<section class="card"><div class="card-head"><h2 class="card-title">' + e('web.quick_actions') + '</h2></div>' +
      '<div class="quick-grid">' +
      '<button type="button" class="quick-btn" data-action="nav" data-screen="send"><span class="quick-ico">' + icon('send') + '</span><span>' + e('send.title') + '</span></button>' +
      '<button type="button" class="quick-btn" data-action="nav" data-screen="receive"><span class="quick-ico">' + icon('receive') + '</span><span>' + e('receive.title') + '</span></button>' +
      '<button type="button" class="quick-btn" data-action="nav" data-screen="history"><span class="quick-ico">' + icon('history') + '</span><span>' + e('history.title') + '</span></button>' +
      '<button type="button" class="quick-btn" data-action="nav" data-screen="contacts"><span class="quick-ico">' + icon('contacts') + '</span><span>' + e('contacts.title') + '</span></button>' +
      '<button type="button" class="quick-btn" data-action="faucet-claim"' + (app.faucetBusy ? ' disabled' : '') + '><span class="quick-ico">' + (app.faucetBusy ? '<span class="spinner spinner-sm"></span>' : icon('download')) + '</span><span>' + e('dashboard.faucet') + '</span></button>' +
      '</div><p class="hint">' + e('dashboard.faucet_help') + '</p></section>' +
      '<section class="card"><div class="card-head"><h2 class="card-title">' + e('web.network') + '</h2>' +
      '<button type="button" class="icon-btn" data-action="refresh" title="' + e('common.refresh') + '" aria-label="' + e('common.refresh') + '"' + (syncing ? ' disabled' : '') + '>' + (syncing ? '<span class="spinner spinner-sm"></span>' : icon('refresh')) + '</button></div>' +
      '<dl class="kv">' +
      '<div><dt>' + e('dashboard.node') + '</dt><dd class="' + (failed ? 'bad' : 'ok') + '"><span class="status-dot ' + (failed ? 'off' : 'on') + '"></span>' + esc(t(nodeStatusKey)) + '</dd></div>' +
      '<div><dt>' + e('dashboard.height') + '</dt><dd class="mono">' + esc(heightText) + '</dd></div>' +
      '<div><dt>' + e('dashboard.status') + '</dt><dd>' + esc(statusText) + '</dd></div>' +
      '</dl>' +
      '<div class="node-url">' + icon('globe') + '<span class="mono truncate">' + esc(state.node.url) + '</span></div>' +
      (failed ? '<p class="hint danger-text" style="margin-top:10px">' + e('web.no_node') + '</p>' : '') +
      '</section></div></div>';
  }

  /* ---------- send ---------- */

  function renderSend() {
    const send = app.send;
    const actions = '<button type="button" class="icon-btn" data-action="refresh" title="' + e('common.refresh') + '" aria-label="' + e('common.refresh') + '">' + icon('refresh') + '</button>';
    if (send.stage === 'success' && send.receipt) return renderSendSuccess(send.receipt, actions);
    if (send.stage === 'review' && send.quote) return renderSendReview(send, actions);
    return renderSendForm(send, actions);
  }

  function renderSendForm(send, actions) {
    const available = app.balance ? app.balance.available_kst : '—';
    const noBalance = app.balance && Number(app.balance.available) === 0;
    const contacts = (app.contacts || []).length ?
      '<div class="chip-row">' + app.contacts.map((c) => '<button type="button" class="chip" data-action="fill-contact" data-id="' + esc(String(c.id)) + '">' + icon('contacts') + '<span>' + esc(c.name) + '</span></button>').join('') + '</div>' : '';
    return screenHead(t('send.title'), t('send.warning'), actions) +
      '<div class="send-grid">' +
      '<section class="card">' +
      '<form data-form="send" novalidate>' +
      '<div class="field"><label class="label" for="send-address">' + e('send.recipient') + '</label>' +
      '<textarea id="send-address" class="textarea mono" rows="2" data-field="send.address" spellcheck="false" autocomplete="off" autocapitalize="none" placeholder="kst1…"' + ia(send, 'address') + '>' + esc(send.address) + '</textarea>' +
      err(send, 'address') +
      (contacts ? '<span class="hint">' + e('contacts.title') + '</span>' + contacts : '') +
      '</div>' +
      '<div class="field"><label class="label" for="send-uri">' + e('send.scan_uri') + '</label>' +
      '<div class="input-row"><input id="send-uri" class="input mono" data-field="send.uri" value="' + esc(send.uri) + '" autocomplete="off" spellcheck="false" autocapitalize="none" placeholder="kostacon:kst1…"' + ia(send, 'uri') + '>' +
      '<button type="button" class="btn btn-secondary" data-action="apply-uri"' + (send.busy ? ' disabled' : '') + '>' + e('send.apply_uri') + '</button></div>' + err(send, 'uri') + '</div>' +
      '<div class="form-grid">' +
      '<div class="field"><label class="label" for="send-amount">' + e('send.amount') + '</label>' +
      '<input id="send-amount" class="input mono" inputmode="decimal" data-field="send.amount" value="' + esc(send.amount) + '" autocomplete="off" spellcheck="false" placeholder="0.00"' + ia(send, 'amount') + '>' + err(send, 'amount') + '</div>' +
      '<div class="field"><label class="label" for="send-fee">' + e('send.fee') + '</label>' +
      '<input id="send-fee" class="input mono" inputmode="decimal" data-field="send.fee" value="' + esc(send.fee) + '" autocomplete="off" spellcheck="false" placeholder="0.01"' + ia(send, 'fee') + '>' +
      '<p class="hint">' + e('send.fee_hint') + '</p>' + err(send, 'fee') + '</div>' +
      '</div>' +
      formErr(send) +
      '<div class="form-actions"><button type="submit" class="btn btn-primary btn-lg btn-block"' + (send.busy ? ' disabled' : '') + '>' + (send.busy ? '<span class="spinner spinner-sm"></span>' : icon('send')) + e('send.confirm') + '</button></div>' +
      '</form>' +
      '</section>' +
      '<div class="send-side">' +
      '<section class="card"><span class="label">' + e('send.available') + '</span>' +
      '<div class="summary-amount mono">' + esc(available) + ' <span class="balance-unit">KST</span></div>' +
      (noBalance ? '<p class="hint" style="margin-top:10px">' + e('send.no_balance') + '</p>' : '') +
      '</section>' +
      '<div class="alert alert-warn">' + icon('alert') + '<div>' + e('send.warning') + '</div></div>' +
      '</div></div>';
  }

  function renderSendReview(send, actions) {
    const quote = send.quote;
    return screenHead(t('send.confirm'), t('send.warning'), actions) +
      '<section class="card review-card">' +
      '<div class="card-head"><h2 class="card-title">' + e('send.confirm') + '</h2></div>' +
      '<dl class="review-list">' +
      '<div class="review-to"><dt>' + e('send.recipient') + '</dt><dd class="mono break">' + esc(quote.address) + '</dd></div>' +
      '<div><dt>' + e('send.amount') + '</dt><dd class="mono review-amount">' + esc(quote.amount_kst) + ' KST</dd></div>' +
      '<div><dt>' + e('send.fee') + '</dt><dd class="mono">' + esc(quote.fee_kst) + ' KST</dd></div>' +
      '<div><dt>' + e('send.available') + '</dt><dd class="mono">' + esc(quote.available_kst) + ' KST</dd></div>' +
      '</dl>' +
      '<div class="alert alert-warn">' + icon('alert') + '<div>' + e('send.warning') + '</div></div>' +
      '<form data-form="send-confirm" novalidate>' +
      '<div class="field"><label class="label" for="send-confirm-phrase">' + e('send.confirm_phrase') + '</label>' +
      '<input id="send-confirm-phrase" class="input mono" data-field="send.confirm" value="' + esc(send.confirm) + '" placeholder="SEND" autocomplete="off" spellcheck="false" autocapitalize="characters" data-autofocus' + ia(send, 'confirm') + '>' +
      err(send, 'confirm') + '<p class="hint">' + e('send.confirm_help') + '</p></div>' +
      formErr(send) +
      '<div class="form-actions"><button type="button" class="btn btn-secondary" data-action="send-back">' + icon('chevronLeft') + e('common.back') + '</button>' +
      '<button type="submit" class="btn btn-primary btn-lg"' + (send.busy || String(send.confirm || '').trim() !== 'SEND' ? ' disabled' : '') + ' data-send-submit>' + (send.busy ? '<span class="spinner spinner-sm"></span>' : icon('send')) + e('send.submit') + '</button></div>' +
      '</form></section>';
  }

  function renderSendSuccess(receipt, actions) {
    return screenHead(t('send.success'), null, actions) +
      '<section class="card success-card">' +
      '<div class="success-ico">' + icon('check') + '</div>' +
      '<h2>' + e('send.success') + '</h2>' +
      '<span class="pill pill-warn">' + e('send.pending') + '</span>' +
      '<div class="txid-block"><span class="label">' + e('send.txid') + '</span><code class="mono break">' + esc(receipt.txid) + '</code></div>' +
      '<dl class="review-list">' +
      '<div class="review-to"><dt>' + e('send.recipient') + '</dt><dd class="mono break">' + esc(receipt.recipient) + '</dd></div>' +
      '<div><dt>' + e('send.amount') + '</dt><dd class="mono review-amount">' + esc(receipt.amount_kst || '') + ' KST</dd></div>' +
      '<div><dt>' + e('send.fee') + '</dt><dd class="mono">' + esc(receipt.fee_kst || '') + ' KST</dd></div>' +
      '</dl>' +
      '<div class="form-actions"><button type="button" class="btn btn-secondary" data-action="send-new">' + icon('send') + e('send.title') + '</button>' +
      '<button type="button" class="btn btn-primary" data-action="nav" data-screen="dashboard">' + icon('dashboard') + e('web.back_to_dashboard') + '</button></div>' +
      '</section>';
  }

  function fillContact(id) {
    const contact = app.contacts.find((c) => String(c.id) === String(id));
    if (!contact) return;
    app.send.address = contact.address;
    delete app.send.errors.address;
    render();
  }

  /* ---------- receive ---------- */

  function renderReceive() {
    const receive = app.receive;
    const actions = '<button type="button" class="icon-btn" data-action="refresh" title="' + e('common.refresh') + '" aria-label="' + e('common.refresh') + '">' + icon('refresh') + '</button>';
    if (!app.addressesLoaded) return screenHead(t('receive.title'), t('receive.subtitle'), actions) + (receive.error ? '<div class="alert alert-danger" role="alert">' + icon('alert') + '<div>' + esc(receive.error) + '</div></div>' : '') + '<div class="card">' + loadingBlock() + '</div>';
    const current = app.currentAddress;
    if (!current) {
      return screenHead(t('receive.title'), t('receive.subtitle'), actions) +
        '<div class="card">' + emptyState('qr', t('subaddresses.empty'), '<button type="button" class="btn btn-primary" data-action="new-subaddress"' + (app.addressesBusy ? ' disabled' : '') + '>' + icon('plus') + e('receive.new_subaddress') + '</button>') + '</div>';
    }
    let qrArea;
    if (receive.qr) {
      qrArea = '<div class="qr-frame"><canvas id="qr-canvas" class="qr-canvas" role="img" aria-label="' + e('receive.qr') + '"></canvas></div>';
    } else if (receive.loading) {
      qrArea = '<div class="qr-placeholder"><span class="spinner spinner-lg"></span><span>' + e('common.loading') + '</span></div>';
    } else {
      qrArea = '<div class="qr-placeholder">' + icon('qr') + '<span>' + e('receive.qr') + '</span></div>';
    }
    return screenHead(t('receive.title'), t('receive.subtitle'), actions) +
      (receive.error ? '<div class="alert alert-danger" role="alert" style="margin-bottom:16px">' + icon('alert') + '<div>' + esc(receive.error) + '</div></div>' : '') +
      '<div class="receive-grid">' +
      '<section class="card qr-card">' +
      '<div class="card-head"><h2 class="card-title">' + e('receive.qr') + '</h2><span class="pill pill-ok"><span class="dot"></span>' + esc(current.is_subaddress ? t('receive.subaddress') : t('receive.main')) + '</span></div>' +
      qrArea +
      '<form data-form="receive-amount" class="receive-amount-form" novalidate>' +
      '<div class="field"><label class="label" for="receive-amount">' + e('receive.amount_optional') + '</label>' +
      '<div class="input-row"><input id="receive-amount" class="input mono" inputmode="decimal" data-field="receive.amount" value="' + esc(receive.amount) + '" placeholder="0" autocomplete="off" spellcheck="false">' +
      '<button type="submit" class="btn btn-secondary"' + (receive.loading ? ' disabled' : '') + '>' + (receive.loading ? '<span class="spinner spinner-sm"></span>' : icon('refresh')) + e('common.refresh') + '</button></div></div>' +
      '</form>' +
      (receive.qr ? '<div class="uri-box"><span class="label">' + e('receive.uri') + '</span><div class="uri-row"><code>' + esc(receive.qr.uri) + '</code>' +
        '<button type="button" class="icon-btn icon-btn-sm" data-action="open-copy" data-copy="uri" title="' + e('receive.copy_address') + '" aria-label="' + e('receive.uri') + '">' + icon('copy') + '</button></div></div>' : '') +
      '</section>' +
      '<div class="receive-side">' +
      '<section class="card">' +
      '<div class="card-head"><h2 class="card-title">' + e('receive.address') + '</h2><span class="pill pill-ok">' + e('receive.current') + '</span></div>' +
      '<div class="stack">' +
      '<div class="address-box mono break">' + esc(current.address) + '</div>' +
      '<div class="address-meta">' +
      '<button type="button" class="btn btn-secondary btn-sm" data-action="open-copy" data-copy="address">' + icon('copy') + e('receive.copy_address') + '</button>' +
      '<button type="button" class="btn btn-primary btn-sm" data-action="new-subaddress"' + (app.addressesBusy ? ' disabled' : '') + '>' + (app.addressesBusy ? '<span class="spinner spinner-sm"></span>' : icon('plus')) + e('receive.new_subaddress') + '</button>' +
      '</div>' +
      '<p class="hint">' + e('receive.subtitle') + '</p>' +
      '</div></section>' +
      '<div class="alert alert-warn">' + icon('alert') + '<div>' + e('receive.copy_warning') + '</div></div>' +
      '</div></div>';
  }

  function drawQr(qr) {
    const canvas = document.getElementById('qr-canvas');
    if (!canvas || !qr || !Array.isArray(qr.modules)) return;
    const modules = qr.modules;
    const size = Number(qr.size) || modules.length;
    if (!size) return;
    const quiet = 4;
    const total = size + quiet * 2;
    const dpr = Math.min(window.devicePixelRatio || 1, 3);
    const pixels = Math.max(240, Math.round(288 * dpr));
    canvas.width = pixels;
    canvas.height = pixels;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.fillStyle = '#ffffff';
    ctx.fillRect(0, 0, pixels, pixels);
    ctx.fillStyle = '#05090e';
    for (let y = 0; y < size; y++) {
      const row = modules[y] || [];
      for (let x = 0; x < size; x++) {
        if (!row[x]) continue;
        const left = Math.floor((x + quiet) * pixels / total);
        const top = Math.floor((y + quiet) * pixels / total);
        const right = Math.floor((x + quiet + 1) * pixels / total);
        const bottom = Math.floor((y + quiet + 1) * pixels / total);
        ctx.fillRect(left, top, Math.max(1, right - left), Math.max(1, bottom - top));
      }
    }
  }

  /* ---------- history ---------- */

  function renderHistory() {
    const syncing = app.sync.status === 'syncing';
    const rows = filteredHistory();
    const filters = [['all', 'history.all'], ['received', 'history.received'], ['coinbase', 'history.coinbase'], ['spent', 'history.spent']];
    const seg = '<div class="seg" role="group" aria-label="' + e('history.filter') + '">' +
      filters.map(([id, key]) => '<button type="button" class="seg-btn' + (app.historyFilter === id ? ' active' : '') + '" data-action="history-filter" data-filter="' + id + '" aria-pressed="' + (app.historyFilter === id ? 'true' : 'false') + '">' + e(key) + '</button>').join('') + '</div>';
    const actions = '<button type="button" class="btn btn-secondary btn-sm" data-action="refresh"' + (syncing ? ' disabled' : '') + '>' + (syncing ? '<span class="spinner spinner-sm"></span>' : icon('refresh')) + e('common.refresh') + '</button>' +
      '<button type="button" class="btn btn-secondary btn-sm" data-action="export-history" data-format="csv"' + (app.history.length ? '' : ' disabled') + '>' + icon('download') + e('history.export') + '</button>' +
      '<button type="button" class="btn btn-secondary btn-sm" data-action="export-history" data-format="json"' + (app.history.length ? '' : ' disabled') + '>' + icon('download') + e('history.export_json') + '</button>';
    let body;
    if (syncing && !app.history.length) {
      body = '<div class="card">' + loadingBlock(t('node.syncing')) + '</div>';
    } else if (!rows.length) {
      body = '<div class="card">' + emptyState('history', t('history.empty')) + '</div>';
    } else {
      const tableRows = rows.map((record) => {
        const status = historyStatus(record);
        const ico = record.kind === 'coinbase' ? 'cube' : 'receive';
        return '<tr>' +
          '<td><span class="inline-kind">' + icon(ico) + '<span>' + esc(kindLabel(record.kind)) + '</span></span></td>' +
          '<td class="amount-cell mono">+' + esc(record.amount_kst) + '</td>' +
          '<td class="mono">' + esc(String(record.height)) + '</td>' +
          '<td class="mono">' + esc(String(record.address_index)) + '</td>' +
          '<td><span class="pill ' + status.cls + '">' + esc(statusLabel(status.key)) + '</span></td>' +
          '<td class="txid-cell"><span class="mono cell-ellipsis" title="' + esc(record.txid) + '">' + esc(shortHash(record.txid)) + '</span></td>' +
          '</tr>';
      }).join('');
      body = '<div class="table-wrap"><table class="table">' +
        '<thead><tr><th>' + e('history.kind') + '</th><th class="amount-cell">' + e('history.amount') + '</th><th>' + e('history.height') + '</th><th>' + e('history.address_index') + '</th><th>' + e('history.status') + '</th><th>' + e('history.txid') + '</th></tr></thead>' +
        '<tbody>' + tableRows + '</tbody></table></div>';
    }
    return screenHead(t('history.title'), app.height !== null && app.height !== undefined ? t('dashboard.height') + ': ' + app.height : null, actions) +
      '<div class="filter-row">' + seg + '</div>' +
      (app.sync.status === 'error' ? '<div class="alert alert-danger" role="alert" style="margin-bottom:16px">' + icon('alert') + '<div><strong>' + e('node.not_running') + '</strong><div class="test-detail">' + esc(app.sync.error || '') + '</div></div></div>' : '') +
      body;
  }

  function csvCell(value) {
    const text = String(value === null || value === undefined ? '' : value);
    return /[",\r\n]/.test(text) ? '"' + text.replace(/"/g, '""') + '"' : text;
  }

  function exportHistory(format) {
    const list = sortedHistory();
    const stamp = new Date().toISOString().replace(/[:.]/g, '-');
    const wallet = (app.state && app.state.active_wallet) || 'wallet';
    if (format === 'json') {
      downloadFile('kostacon-history-' + wallet + '-' + stamp + '.json', JSON.stringify(list, null, 2), 'application/json');
      return;
    }
    const header = ['txid', 'output_index', 'address_index', 'kind', 'amount_atomic', 'amount_kst', 'height', 'unlock_height', 'spent', 'status', 'key_image'];
    const lines = list.map((record) => {
      const status = historyStatus(record).key;
      return [record.txid, record.output_index, record.address_index, record.kind, record.amount_atomic, record.amount_kst, record.height, record.unlock_height, record.spent ? 'true' : 'false', status, record.key_image || ''].map(csvCell).join(',');
    });
    downloadFile('kostacon-history-' + wallet + '-' + stamp + '.csv', header.join(',') + '\r\n' + lines.join('\r\n') + (lines.length ? '\r\n' : ''), 'text/csv');
  }

  /* ---------- subaddresses ---------- */

  function renderSubaddresses() {
    const actions = '<button type="button" class="btn btn-primary" data-action="new-subaddress"' + (app.addressesBusy ? ' disabled' : '') + '>' + (app.addressesBusy ? '<span class="spinner spinner-sm"></span>' : icon('plus')) + e('subaddresses.new') + '</button>';
    let body;
    if (!app.addressesLoaded) {
      body = '<div class="card">' + loadingBlock() + '</div>';
    } else if (!app.addresses.length) {
      body = '<div class="card">' + emptyState('subaddresses', t('subaddresses.empty')) + '</div>';
    } else {
      const rows = app.addresses.map((addr) => '<tr' + (addr.is_current ? ' class="is-current"' : '') + '>' +
        '<td class="mono">' + esc(String(addr.index)) + '</td>' +
        '<td><span class="mono break">' + esc(addr.address) + '</span></td>' +
        '<td><span class="pill ' + (addr.is_subaddress ? 'pill-muted' : 'pill-ok') + '">' + esc(addr.is_subaddress ? t('subaddresses.sub') : t('subaddresses.main')) + '</span></td>' +
        '<td>' + (addr.is_current ? '<span class="pill pill-ok"><span class="dot"></span>' + e('receive.current') + '</span>' : '') + '</td>' +
        '<td class="actions-cell"><button type="button" class="icon-btn icon-btn-sm" data-action="open-copy" data-copy="address" data-id="' + esc(String(addr.index)) + '" title="' + e('subaddresses.copy') + '" aria-label="' + e('subaddresses.copy') + '">' + icon('copy') + '</button></td>' +
        '</tr>').join('');
      body = '<div class="table-wrap"><table class="table">' +
        '<thead><tr><th>' + e('subaddresses.index') + '</th><th>' + e('subaddresses.address') + '</th><th>' + e('subaddresses.type') + '</th><th>' + e('receive.current') + '</th><th></th></tr></thead>' +
        '<tbody>' + rows + '</tbody></table></div>';
    }
    return screenHead(t('subaddresses.title'), t('subaddresses.subtitle'), actions) + body;
  }

  /* ---------- contacts ---------- */

  function contactInitials(name) {
    return String(name || '?').trim().split(/\s+/).slice(0, 2).map((part) => part.slice(0, 1)).join('').toUpperCase() || '?';
  }

  function renderContacts() {
    const actions = '<button type="button" class="btn btn-primary" data-action="contact-add">' + icon('userPlus') + e('contacts.add') + '</button>' +
      '<button type="button" class="btn btn-secondary" data-action="contacts-export">' + icon('download') + e('contacts.export') + '</button>';
    let list;
    if (!app.contactsLoaded) {
      list = '<div class="card">' + loadingBlock() + '</div>';
    } else if (!app.contacts.length) {
      list = '<div class="card">' + emptyState('contacts', t('contacts.empty'), '<button type="button" class="btn btn-primary" data-action="contact-add">' + icon('userPlus') + e('contacts.add') + '</button>') + '</div>';
    } else {
      list = '<div class="contact-list">' + app.contacts.map((contact) => '<article class="contact-card">' +
        '<span class="avatar">' + esc(contactInitials(contact.name)) + '</span>' +
        '<div class="contact-main"><span class="contact-name">' + esc(contact.name) + '</span>' +
        '<span class="contact-addr mono break">' + esc(contact.address) + '</span>' +
        (contact.note ? '<span class="contact-note">' + esc(contact.note) + '</span>' : '') + '</div>' +
        '<div class="contact-actions">' +
        '<button type="button" class="icon-btn icon-btn-sm" data-action="open-copy" data-copy="contact" data-id="' + esc(String(contact.id)) + '" title="' + e('receive.copy_address') + '" aria-label="' + e('receive.copy_address') + '">' + icon('copy') + '</button>' +
        '<button type="button" class="icon-btn icon-btn-sm" data-action="contact-edit" data-id="' + esc(String(contact.id)) + '" title="' + e('contacts.edit') + '" aria-label="' + e('contacts.edit') + '">' + icon('edit') + '</button>' +
        '<button type="button" class="icon-btn icon-btn-sm" data-action="contact-remove" data-id="' + esc(String(contact.id)) + '" title="' + e('contacts.remove') + '" aria-label="' + e('contacts.remove') + '">' + icon('trash') + '</button>' +
        '</div></article>').join('') + '</div>';
    }
    const form = app.importForm;
    let report = '';
    if (form.report) {
      report = '<div class="report">' + icon('checkCircle') + '<span>' + e('contacts.imported') + ': ' + esc(String(form.report.imported)) + ' / ' + esc(String(form.report.skipped)) + '</span></div>';
    }
    const importCard = '<section class="card"><div class="card-head"><h2 class="card-title">' + e('contacts.import') + '</h2></div>' +
      '<form data-form="contacts-import" novalidate>' +
      '<div class="field"><label class="label" for="contacts-import-file">' + e('contacts.import') + '</label>' +
      '<input id="contacts-import-file" type="file" accept=".json,application/json" data-file="contacts">' +
      '<span id="contacts-import-filename" class="file-note"' + (form.fileName ? '' : ' hidden') + '>' + esc(form.fileName) + '</span></div>' +
      '<div class="field"><label class="sr-only" for="contacts-import-text">' + e('contacts.import') + '</label>' +
      '<textarea id="contacts-import-text" class="textarea mono" rows="5" data-field="importForm.text" spellcheck="false" autocomplete="off" autocapitalize="none"' + (form.error ? ' aria-invalid="true"' : '') + '>' + esc(form.text) + '</textarea>' +
      (form.error ? '<p class="field-error" role="alert">' + icon('alert') + '<span>' + esc(form.error) + '</span></p>' : '') + '</div>' +
      '<div class="field"><span class="label">' + e('contacts.import') + '</span>' +
      '<label class="check"><input type="radio" name="contacts-import-mode" value="merge" data-field="importForm.mode"' + (form.mode === 'merge' ? ' checked' : '') + '><span>' + e('contacts.merge') + '</span></label>' +
      '<label class="check"><input type="radio" name="contacts-import-mode" value="replace" data-field="importForm.mode"' + (form.mode === 'replace' ? ' checked' : '') + '><span>' + e('contacts.replace') + '</span></label></div>' +
      report +
      '<div class="form-actions"><button type="submit" class="btn btn-primary btn-block"' + (form.busy ? ' disabled' : '') + '>' + (form.busy ? '<span class="spinner spinner-sm"></span>' : icon('upload')) + e('contacts.import') + '</button></div>' +
      '</form></section>';
    return screenHead(t('contacts.title'), t('contacts.subtitle'), actions) +
      '<div class="contacts-grid"><div>' + list + '</div><div class="contacts-side">' + importCard + '</div></div>';
  }

  /* ---------- settings ---------- */

  function renderSettings() {
    const state = app.state;
    const prefs = app.prefs;
    const node = app.node;
    const pw = app.pw;
    const seedForm = app.seedForm;
    const backup = app.backupForm;
    const actions = '<button type="button" class="btn btn-secondary" data-action="lock-now">' + icon('lock') + e('lock.lock') + '</button>';

    const nodeCard = '<section class="card">' +
      '<div class="card-head"><h2 class="card-title">' + e('settings.node') + '</h2>' + (state.node.overridden ? '<span class="pill pill-warn">--node</span>' : '') + '</div>' +
      '<form data-form="node" novalidate>' +
      '<div class="field"><label class="label" for="settings-node-url">' + e('settings.node') + '</label>' +
      '<input id="settings-node-url" class="input mono" type="url" data-field="node.url" value="' + esc(node.url) + '" autocomplete="off" spellcheck="false" autocapitalize="none"' + (node.error ? ' aria-invalid="true"' : '') + '>' +
      '<p class="hint">' + e('settings.node_help') + '</p>' +
      (node.error ? '<p class="field-error" role="alert">' + icon('alert') + '<span>' + esc(node.error) + '</span></p>' : '') + '</div>' +
      '<div class="form-actions">' +
      '<button type="button" class="btn btn-secondary" data-action="test-node"' + (node.testBusy ? ' disabled' : '') + '>' + (node.testBusy ? '<span class="spinner spinner-sm"></span>' : icon('globe')) + e('settings.test_connection') + '</button>' +
      '<button type="submit" class="btn btn-primary"' + (node.busy ? ' disabled' : '') + '>' + (node.busy ? '<span class="spinner spinner-sm"></span>' : icon('check')) + e('common.save') + '</button>' +
      '</div></form>' +
      (node.test ? renderNodeTest(node.test) : '') +
      '<div class="node-url">' + icon('globe') + '<span class="mono truncate">' + esc(state.node.url) + '</span></div>' +
      (node.test && node.test.reachable ? '' : '') +
      '</section>';

    const prefsCard = '<section class="card"><div class="card-head"><h2 class="card-title">' + e('settings.title') + '</h2></div>' +
      '<form data-form="prefs" novalidate><div class="form-grid">' +
      '<div class="field"><label class="label" for="prefs-theme">' + e('settings.theme') + '</label>' +
      '<select id="prefs-theme" class="select" data-field="prefs.theme">' +
      '<option value="dark"' + (prefs.theme === 'dark' ? ' selected' : '') + '>' + e('settings.dark') + '</option>' +
      '<option value="light"' + (prefs.theme === 'light' ? ' selected' : '') + '>' + e('settings.light') + '</option></select></div>' +
      '<div class="field"><label class="label" for="prefs-language">' + e('settings.language') + '</label>' +
      '<select id="prefs-language" class="select" data-field="prefs.language">' +
      '<option value="en"' + (prefs.language === 'en' ? ' selected' : '') + '>' + e('settings.english') + '</option>' +
      '<option value="ru"' + (prefs.language === 'ru' ? ' selected' : '') + '>' + e('settings.russian') + '</option></select></div>' +
      '<div class="field"><label class="label" for="prefs-ui-scale">' + e('settings.ui_scale') + '</label>' +
      '<select id="prefs-ui-scale" class="select" data-field="prefs.ui_scale">' +
      ['100', '125', '150', '200'].map((value) => '<option value="' + value + '"' + (String(prefs.ui_scale || '100') === value ? ' selected' : '') + '>' + scaleLabel(value) + '</option>').join('') + '</select>' +
      '<p class="hint">' + e('settings.ui_scale_help') + '</p></div>' +
      '<div class="field span-2"><label class="label" for="prefs-autolock">' + e('settings.autolock') + '</label>' +
      '<input id="prefs-autolock" class="input mono" inputmode="numeric" data-field="prefs.autolock_secs" value="' + esc(prefs.autolock_secs) + '" autocomplete="off"' + (prefs.errors.autolock_secs ? ' aria-invalid="true"' : '') + '>' +
      '<p class="hint">' + e('settings.autolock_help') + '</p>' + err(prefs, 'autolock_secs') + '</div>' +
      '<div class="field span-2"><label class="check"><input type="checkbox" data-field="prefs.color"' + (prefs.color ? ' checked' : '') + '><span>' + e('settings.color') + '</span></label></div>' +
      '<div class="field span-2"><label class="check"><input type="checkbox" data-field="prefs.auto_update"' + (prefs.auto_update ? ' checked' : '') + '><span>' + e('settings.auto_update') + '</span></label><p class="hint">' + e('settings.auto_update_help') + '</p></div>' +
      '</div>' + formErr(prefs) +
      '<div class="form-actions"><button type="submit" class="btn btn-primary"' + (prefs.busy ? ' disabled' : '') + '>' + (prefs.busy ? '<span class="spinner spinner-sm"></span>' : icon('check')) + e('common.save') + '</button></div>' +
      '</form></section>';

    const passwordCard = '<section class="card"><div class="card-head"><h2 class="card-title">' + e('settings.password') + '</h2></div>' +
      '<form data-form="password" novalidate>' +
      '<div class="field"><label class="label" for="pw-current">' + e('settings.current_password') + '</label>' +
      '<div class="input-wrap"><input id="pw-current" class="input" type="password" data-field="pw.current" value="' + esc(pw.current) + '" autocomplete="current-password"' + ia(pw, 'current_password') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="pw-current" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' + err(pw, 'current_password') + '</div>' +
      '<div class="field"><label class="label" for="pw-new">' + e('settings.new_password') + '</label>' +
      '<div class="input-wrap"><input id="pw-new" class="input" type="password" data-field="pw.next" data-strength-target="pw-strength" value="' + esc(pw.next) + '" autocomplete="new-password"' + ia(pw, 'new_password') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="pw-new" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' +
      '<div class="strength" id="pw-strength" aria-live="polite"></div>' + err(pw, 'new_password') + '</div>' +
      '<div class="field"><label class="label" for="pw-new2">' + e('settings.password_confirm') + '</label>' +
      '<div class="input-wrap"><input id="pw-new2" class="input" type="password" data-field="pw.next2" value="' + esc(pw.next2) + '" autocomplete="new-password"' + ia(pw, 'new_password2') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="pw-new2" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' + err(pw, 'new_password2') + '</div>' +
      formErr(pw) +
      '<div class="form-actions"><button type="submit" class="btn btn-primary"' + (pw.busy ? ' disabled' : '') + '>' + (pw.busy ? '<span class="spinner spinner-sm"></span>' : icon('key')) + e('settings.password') + '</button></div>' +
      '</form></section>';

    const backupCard = '<section class="card"><div class="card-head"><h2 class="card-title">' + e('backup.export') + '</h2></div>' +
      '<p class="modal-text" style="margin-bottom:14px">' + e('backup.warning') + '</p>' +
      '<form data-form="backup" novalidate>' +
      '<div class="field"><label class="label" for="backup-password">' + e('backup.password') + '</label>' +
      '<div class="input-wrap"><input id="backup-password" class="input" type="password" data-field="backupForm.password" value="' + esc(backup.password) + '" autocomplete="new-password"' + ia(backup, 'password') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="backup-password" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' + err(backup, 'password') + '</div>' +
      '<div class="field"><label class="label" for="backup-password2">' + e('backup.password_confirm') + '</label>' +
      '<div class="input-wrap"><input id="backup-password2" class="input" type="password" data-field="backupForm.password2" value="' + esc(backup.password2) + '" autocomplete="new-password"' + ia(backup, 'password2') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="backup-password2" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' + err(backup, 'password2') + '</div>' +
      formErr(backup) +
      '<div class="form-actions"><button type="submit" class="btn btn-primary"' + (backup.busy ? ' disabled' : '') + '>' + (backup.busy ? '<span class="spinner spinner-sm"></span>' : icon('download')) + e('backup.export') + '</button></div>' +
      '</form></section>';

    const seedCard = '<section class="card danger-zone"><div class="card-head"><h2 class="card-title">' + e('backup.seed_export') + '</h2></div>' +
      '<div class="alert alert-warn" style="margin-bottom:14px">' + icon('alert') + '<div><strong>' + e('backup.seed_warning') + '</strong><br>' + e('backup.export_seed_hint') + '</div></div>' +
      '<form data-form="seed" novalidate>' +
      '<div class="field"><label class="label" for="seed-password">' + e('onboarding.password') + '</label>' +
      '<div class="input-wrap"><input id="seed-password" class="input" type="password" data-field="seedForm.password" value="' + esc(seedForm.password) + '" autocomplete="off"' + ia(seedForm, 'password') + '>' +
      '<button type="button" class="reveal-btn" data-action="toggle-pw" data-target="seed-password" aria-label="' + e('common.show') + '">' + icon('eye') + '</button></div>' + err(seedForm, 'password') + '</div>' +
      '<div class="field"><label class="label" for="seed-confirm">' + e('backup.seed_confirm') + '</label>' +
      '<input id="seed-confirm" class="input mono" data-field="seedForm.confirm" value="' + esc(seedForm.confirm) + '" placeholder="SHOW SEED" autocomplete="off" spellcheck="false" autocapitalize="characters"' + ia(seedForm, 'confirm') + '>' + err(seedForm, 'confirm') + '</div>' +
      formErr(seedForm) +
      '<div class="form-actions"><button type="submit" class="btn btn-danger"' + (seedForm.busy ? ' disabled' : '') + '>' + (seedForm.busy ? '<span class="spinner spinner-sm"></span>' : icon('key')) + e('backup.seed_export') + '</button></div>' +
      '</form></section>';

    const otherCard = '<section class="card">' +
      '<div class="form-actions spread" style="margin-top:0">' +
      '<button type="button" class="btn btn-secondary" data-action="lock-now">' + icon('lock') + e('settings.lock_now') + '</button>' +
      '<button type="button" class="btn btn-ghost" data-action="settings-reset">' + icon('refresh') + e('settings.reset_ui') + '</button>' +
      '</div></section>';

    return screenHead(t('settings.title'), t('settings.subtitle'), actions) +
      '<div class="settings-grid">' +
      '<div class="settings-col">' + nodeCard + prefsCard + passwordCard + '</div>' +
      '<div class="settings-col">' + seedCard + backupCard + otherCard + '</div>' +
      '</div>';
  }

  function renderNodeTest(test) {
    if (test.reachable) {
      const details = [];
      if (test.height !== null && test.height !== undefined) details.push(e('dashboard.height') + ': ' + esc(String(test.height)));
      if (test.info && test.info.version) details.push(e('help.version') + ': ' + esc(String(test.info.version)));
      if (test.info && test.info.network) details.push(esc(String(test.info.network)));
      return '<div class="alert alert-ok test-result" role="status">' + icon('checkCircle') + '<div><strong>' + e('settings.test_ok') + '</strong>' +
        (details.length ? '<div class="test-detail">' + details.join(' · ') + '</div>' : '') + '</div></div>';
    }
    return '<div class="alert alert-danger test-result" role="alert">' + icon('alert') + '<div><strong>' + e('settings.test_failed') + '</strong>' +
      (test.error ? '<div class="test-detail">' + esc(test.error) + '</div>' : '') + '</div></div>';
  }

  /* ---------- help ---------- */

  function renderHelp() {
    const state = app.state;
    const protocol = state.protocol || {};
    return screenHead(t('help.title'), t('help.testnet')) +
      '<div class="help-grid">' +
      '<section class="card help-card"><h2 class="card-title">' + e('help.about') + '</h2><p>' + e('help.about_text') + '</p>' +
      '<div class="meta-list">' +
      '<div class="meta-item"><span class="label">' + e('help.version') + '</span><span class="value mono">' + esc(state.version) + '</span></div>' +
      '<div class="meta-item"><span class="label">' + e('help.protocol') + '</span><span class="value mono">' + esc(protocol.wallet_format || '') + ' · API ' + esc(String(protocol.rpc_api === undefined ? '' : protocol.rpc_api)) + '</span></div>' +
      '<div class="meta-item"><span class="label">' + e('web.network') + '</span><span class="value mono">' + esc(protocol.network || '') + '</span></div>' +
      '<div class="meta-item"><span class="label">' + e('help.testnet') + '</span><span class="value danger-text">' + e('app.testnet') + '</span></div>' +
      '</div></section>' +
      '<section class="card help-card"><h2 class="card-title">' + e('help.security') + '</h2><p>' + e('help.security_text') + '</p><p>' + e('help.offline') + '</p>' +
      '<div class="kbd-row"><button type="button" class="btn btn-secondary btn-sm" data-action="clear-clipboard">' + icon('clipboard') + e('web.clean_clipboard') + '</button></div></section>' +
      '<section class="card help-card"><h2 class="card-title">' + e('help.keys') + '</h2><p>' + e('help.keys_gui') + '</p>' +
      '<div class="kbd-row"><kbd>Esc</kbd><kbd>Ctrl</kbd> + <kbd>L</kbd></div></section>' +
      '<section class="card help-card"><h2 class="card-title">' + e('help.docs') + '</h2><p>' + e('help.docs_text') + '</p></section>' +
      '</div>';
  }

  /* ------------------------------------------------------------------ */
  /* Event delegation                                                    */
  /* ------------------------------------------------------------------ */

  function togglePassword(id) {
    const input = document.getElementById(id);
    if (!input) return;
    const show = input.type === 'password';
    input.type = show ? 'text' : 'password';
    const button = input.parentElement && input.parentElement.querySelector('.reveal-btn');
    if (button) {
      button.innerHTML = icon(show ? 'eyeOff' : 'eye');
      button.setAttribute('aria-label', t(show ? 'common.hide' : 'common.show'));
      button.setAttribute('aria-pressed', show ? 'true' : 'false');
    }
  }

  async function applyAction(action, target, event) {
    switch (action) {
      case 'nav':
        navigate(target.dataset.screen || 'dashboard');
        break;
      case 'onboarding-open': {
        const mode = target.dataset.mode || 'welcome';
        app.onboarding = mode === 'welcome' ? 'welcome' : mode;
        app.onboard.errors = {};
        app.onboard.formError = null;
        app.onboard.busy = false;
        app.onboard.password = '';
        app.onboard.password2 = '';
        app.onboard.import_password = '';
        app.onboard.import_password2 = '';
        app.onboard.backup_password = '';
        render();
        break;
      }
      case 'onboarding-back':
        backOnboarding();
        break;
      case 'onboarding-devnet':
        await startLocalDevnetFromOnboarding();
        break;
      case 'onboarding-connect':
        await connectExistingNode();
        break;
      case 'faucet-claim':
        await claimFaucet();
        break;
      case 'toggle-pw':
        togglePassword(target.dataset.target);
        break;
      case 'refresh':
        await syncNow(true);
        break;
      case 'lock-now':
        await lockNow();
        break;
      case 'send-back':
        app.send.stage = 'form';
        app.send.quote = null;
        app.send.confirm = '';
        app.send.errors = {};
        app.send.formError = null;
        render();
        break;
      case 'send-new':
        app.send = freshSend();
        render();
        break;
      case 'apply-uri':
        await applySendUri();
        break;
      case 'fill-contact':
        fillContact(target.dataset.id);
        break;
      case 'open-copy':
        openCopyModal(target.dataset.copy, target.dataset.id !== undefined ? target.dataset.id : null);
        break;
      case 'receive-refresh':
        await loadQr(true);
        break;
      case 'new-subaddress':
        await createSubaddress();
        break;
      case 'history-filter':
        app.historyFilter = target.dataset.filter || 'all';
        render();
        break;
      case 'export-history':
        exportHistory(target.dataset.format);
        break;
      case 'contact-add':
        openContactModal(null);
        break;
      case 'contact-edit':
        openContactModal(target.dataset.id);
        break;
      case 'contact-remove':
        openContactRemove(target.dataset.id);
        break;
      case 'contacts-export':
        await exportContacts();
        break;
      case 'test-node':
        await testNode();
        break;
      case 'settings-reset':
        await resetPrefs();
        break;
      case 'seed-continue':
        continueAfterSeed();
        break;
      case 'modal-close':
        closeModal();
        break;
      case 'modal-confirm':
        await runModalConfirm();
        break;
      case 'copy-confirm':
        await runCopyConfirm();
        break;
      case 'clear-clipboard':
        await clearClipboard();
        break;
      case 'boot-reload':
        location.reload();
        break;
      default:
        break;
    }
  }

  document.addEventListener('click', (event) => {
    const target = event.target && event.target.closest ? event.target.closest('[data-action]') : null;
    if (!target) return;
    const action = target.dataset.action;
    if (action === 'modal-overlay') {
      if (event.target === target) closeModal();
      return;
    }
    Promise.resolve(applyAction(action, target, event)).catch((failure) => handleUnexpected(failure));
  });

  document.addEventListener('submit', (event) => {
    const form = event.target && event.target.closest ? event.target.closest('form[data-form]') : null;
    if (!form) return;
    event.preventDefault();
    const kind = form.dataset.form;
    Promise.resolve(submitForm(kind)).catch((failure) => handleUnexpected(failure));
  });

  async function handleFieldValue(el) {
    const input = el.target;
    if (!input || !input.matches) return;
    if (input.matches('[data-file]')) {
      const file = input.files && input.files[0];
      if (!file) return;
      if (file.size > MAX_FILE_BYTES) {
        toast(t('common.error'), 'error');
        input.value = '';
        return;
      }
      const kind = input.dataset.file;
      let text = '';
      try { text = await file.text(); } catch (readError) { toast(t('common.error'), 'error'); return; }
      if (kind === 'backup') {
        app.onboard.backup_text = text;
        app.onboard.backupFileName = file.name;
        const area = document.getElementById('onboard-backup-text');
        if (area) area.value = text;
        const name = document.getElementById('onboard-backup-filename');
        if (name) { name.textContent = file.name; name.hidden = false; }
      } else if (kind === 'contacts') {
        app.importForm.text = text;
        app.importForm.fileName = file.name;
        const area = document.getElementById('contacts-import-text');
        if (area) area.value = text;
        const name = document.getElementById('contacts-import-filename');
        if (name) { name.textContent = file.name; name.hidden = false; }
      }
      return;
    }
    if (!input.matches('[data-field]')) return;
    if (input.type === 'radio' && !input.checked) return;
    const value = input.type === 'checkbox' ? !!input.checked : input.value;
    const path = input.dataset.field;
    setPath(path, value);
    if (path === 'prefs.ui_scale') {
      const scale = applyUiScale(value);
      app.prefs.ui_scale = scale;
      try { sessionStorage.setItem(UI_SCALE_KEY, scale); } catch (notAvailable) { /* display preference only */ }
    }
    if (path === 'send.confirm') {
      const button = document.querySelector('[data-send-submit]');
      if (button) button.disabled = app.send.busy || String(value).trim() !== 'SEND';
    }
    if (path === 'seedGate.saved') {
      const button = document.querySelector('[data-seed-continue]');
      if (button) button.disabled = !(app.seedGate.saved && app.seedGate.seed && app.seedGate.seed.mnemonic);
    }
    if (input.dataset.strengthTarget) {
      scheduleStrength(value, input.dataset.strengthTarget);
    }
  }

  document.addEventListener('input', (event) => {
    handleFieldValue(event).catch(() => { /* ignore */ });
  });
  document.addEventListener('change', (event) => {
    handleFieldValue(event).catch(() => { /* ignore */ });
  });

  function trapFocus(event) {
    const root = document.getElementById('modal-root');
    const dialog = root && root.querySelector('.modal');
    if (!dialog) return;
    const focusables = Array.from(dialog.querySelectorAll('button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])')).filter((el) => el.offsetParent !== null);
    if (!focusables.length) return;
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    if (event.shiftKey && (document.activeElement === first || !dialog.contains(document.activeElement))) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && (document.activeElement === last || !dialog.contains(document.activeElement))) {
      event.preventDefault();
      first.focus();
    }
  }

  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && app.modal) {
      event.preventDefault();
      closeModal();
      return;
    }
    if ((event.ctrlKey || event.metaKey) && !event.altKey && (event.key === 'l' || event.key === 'L')) {
      if (app.state && app.state.unlocked) {
        event.preventDefault();
        lockNow().catch((failure) => handleUnexpected(failure));
      }
      return;
    }
    if (event.key === 'Tab' && app.modal) trapFocus(event);
  });

  window.addEventListener('hashchange', onHashChange);
  window.addEventListener('beforeunload', () => { clearSensitive(); });

  /* ------------------------------------------------------------------ */
  /* Boot                                                                */
  /* ------------------------------------------------------------------ */

  async function boot() {
    if (!TOKEN) {
      app.bootError = 'Missing session token in the bootstrap page. Open the URL printed by kostacon-wallet-gui.';
      render();
      return;
    }
    await bootLoad();
    window.setInterval(onTick, 5000);
    window.setInterval(updateCountdown, 1000);
  }

  async function bootLoad() {
    app.bootError = null;
    applyUiScale(readUiScale());
    try {
      const state = await api('/api/state');
      await refreshCatalog(state.settings.language || 'en');
      setState(state);
      app.pendingBackup = readPendingBackup();
      if (app.pendingBackup && !state.wallets.some((w) => w.name === app.pendingBackup)) clearPendingBackup();
      const hash = (location.hash || '').replace(/^#\/?/, '');
      app.screen = SCREENS.includes(hash) ? hash : 'dashboard';
      app.onboarding = state.wallets.length === 0 ? 'welcome' : null;
      app.autoLocked = false;
      render();
      const gate = state.unlocked && app.pendingBackup && app.pendingBackup === state.active_wallet;
      if (state.unlocked && state.wallets.length > 0 && !gate) {
        onEnterScreen(app.screen);
        render();
      }
    } catch (failure) {
      app.bootError = (failure && failure.message) ? failure.message : t('common.error');
      render();
    }
  }

  boot().catch((failure) => {
    app.bootError = (failure && failure.message) ? failure.message : 'startup failed';
    render();
  });
})();
