/*
 * KoStacon testnet status page logic (v0.8.0).
 *
 * The page reads ONE operator-published JSON snapshot. It never invents values:
 * a missing, misconfigured, unreachable, timed-out or malformed endpoint is
 * rendered as an explicit state with dashes instead of numbers.
 *
 * All remote text is inserted with textContent only. The pure helpers at the
 * top are exported for the dependency-free Node tests in website/tests/.
 */
(function () {
  "use strict";

  var DEFAULTS = {
    statusEndpoint: "",
    statusTimeoutMs: 8000,
    statusStaleAfterMs: 900000,
    statusRefreshMs: 60000
  };
  var HEALTH_VALUES = ["ok", "degraded", "down"];
  var HEALTH_LABELS = { ok: "OK", degraded: "Degraded", down: "Down" };
  var ISO_TIMESTAMP = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,9})?(?:[Zz]|[+-]\d{2}:\d{2})$/;
  var MAX_RESPONSE_CHARS = 65536;
  var MAX_FUTURE_SKEW_MS = 5 * 60 * 1000;
  var TIMEOUT_MIN_MS = 1000;
  var TIMEOUT_MAX_MS = 60000;
  var STALE_MIN_MS = 60000;
  var STALE_MAX_MS = 7 * 24 * 60 * 60 * 1000;
  var REFRESH_MIN_MS = 15000;
  var REFRESH_MAX_MS = 3600000;

  /* ---------- Pure helpers (also exported for Node tests) ---------- */

  function isPlainObject(value) {
    return value !== null && typeof value === "object" && !Array.isArray(value);
  }

  function describeValue(value) {
    if (value === null) {
      return "null";
    }
    if (Array.isArray(value)) {
      return "an array";
    }
    if (typeof value === "string") {
      return value.length > 24 ? "a string starting with \"" + value.slice(0, 24) + "\"" : "the string \"" + value + "\"";
    }
    if (typeof value === "number" || typeof value === "boolean") {
      return "the " + typeof value + " " + String(value);
    }
    return "a value of type " + typeof value;
  }

  function clampDuration(value, fallback, minimum, maximum) {
    var number = (typeof value === "number" && Number.isFinite(value)) ? value : fallback;
    return Math.min(maximum, Math.max(minimum, number));
  }

  function readRefreshInterval(value) {
    if (value === undefined || value === null) {
      return DEFAULTS.statusRefreshMs;
    }
    if (typeof value !== "number" || !Number.isFinite(value)) {
      return DEFAULTS.statusRefreshMs;
    }
    if (value <= 0) {
      return 0;
    }
    return clampDuration(value, DEFAULTS.statusRefreshMs, REFRESH_MIN_MS, REFRESH_MAX_MS);
  }

  function isLoopbackHost(hostname) {
    return hostname === "localhost" || hostname === "127.0.0.1" || hostname === "::1" || hostname === "[::1]";
  }

  /*
   * Resolve the configured status endpoint against the page URL.
   * Returns one of:
   *   { kind: "missing" }
   *   { kind: "invalid", reason: "..." }
   *   { kind: "ok", url: "https://...", sameOrigin: boolean }
   */
  function resolveEndpoint(raw, baseHref) {
    if (typeof raw !== "string" || raw.trim() === "") {
      return { kind: "missing" };
    }
    var base;
    try {
      base = new URL(baseHref);
    } catch (error) {
      return { kind: "invalid", reason: "The page URL could not be resolved, so statusEndpoint cannot be interpreted." };
    }
    var url;
    try {
      url = new URL(raw.trim(), base.href);
    } catch (error) {
      return { kind: "invalid", reason: "statusEndpoint is not a valid URL." };
    }
    if (url.protocol !== "https:" && url.protocol !== "http:") {
      return { kind: "invalid", reason: "statusEndpoint must use http or https." };
    }
    if (base.protocol === "https:" && url.protocol === "http:" && !isLoopbackHost(url.hostname)) {
      return { kind: "invalid", reason: "statusEndpoint uses plain http on an https page and would be blocked as mixed content; use https." };
    }
    if (url.username || url.password) {
      return { kind: "invalid", reason: "statusEndpoint must not contain credentials; the page sends no authentication." };
    }
    return { kind: "ok", url: url.href, sameOrigin: url.origin === base.origin };
  }

  /*
   * Validate and normalise a status payload (schema 1).
   * Returns { ok: true, data: {...} } or { ok: false, errors: ["..."] }.
   */
  function validatePayload(payload) {
    if (!isPlainObject(payload)) {
      return { ok: false, errors: ["The response must be a JSON object."] };
    }
    var errors = [];

    if (Object.prototype.hasOwnProperty.call(payload, "schema") && payload.schema !== 1) {
      errors.push("schema must be the number 1 (got " + describeValue(payload.schema) + ").");
    }

    var chainHeight = payload.chain_height;
    if (chainHeight === undefined) {
      errors.push("chain_height is missing.");
    } else if (typeof chainHeight !== "number" || !Number.isSafeInteger(chainHeight) || chainHeight < 0) {
      errors.push("chain_height must be a non-negative integer.");
    }

    var peerCount = payload.peer_count;
    if (peerCount === undefined) {
      errors.push("peer_count is missing.");
    } else if (typeof peerCount !== "number" || !Number.isSafeInteger(peerCount) || peerCount < 0) {
      errors.push("peer_count must be a non-negative integer.");
    }

    var synced = payload.synced;
    if (typeof synced !== "boolean") {
      errors.push("synced must be true or false.");
    }

    var health = null;
    if (typeof payload.health !== "string") {
      errors.push("health must be one of \"ok\", \"degraded\" or \"down\".");
    } else {
      health = payload.health.trim().toLowerCase();
      if (HEALTH_VALUES.indexOf(health) === -1) {
        errors.push("health must be one of \"ok\", \"degraded\" or \"down\".");
        health = null;
      }
    }

    var updatedAt = NaN;
    var updatedAtRaw = "";
    if (payload.updated_at === undefined) {
      errors.push("updated_at is missing.");
    } else if (typeof payload.updated_at !== "string" || !ISO_TIMESTAMP.test(payload.updated_at.trim())) {
      errors.push("updated_at must be an ISO 8601 date-time with a timezone, for example 2027-01-02T03:54:53Z.");
    } else {
      updatedAtRaw = payload.updated_at.trim();
      updatedAt = Date.parse(updatedAtRaw.replace(/z$/, "Z"));
      if (!Number.isFinite(updatedAt)) {
        errors.push("updated_at is not a valid date-time.");
      }
    }

    var network = null;
    if (payload.network !== undefined) {
      if (typeof payload.network !== "string" || payload.network.trim().toLowerCase() !== "testnet") {
        errors.push("network must be \"testnet\" when present; this site only reports the KoStacon testnet.");
      } else {
        network = "testnet";
      }
    }

    var version = null;
    if (payload.version !== undefined) {
      if (typeof payload.version !== "string" || payload.version.trim() === "" || payload.version.trim().length > 64 || /[\u0000-\u001f\u007f]/.test(payload.version)) {
        errors.push("version must be a non-empty string of at most 64 characters when present.");
      } else {
        version = payload.version.trim();
      }
    }

    if (errors.length > 0) {
      return { ok: false, errors: errors };
    }
    return {
      ok: true,
      data: {
        chainHeight: chainHeight,
        peerCount: peerCount,
        synced: synced,
        health: health,
        updatedAt: updatedAt,
        updatedAtRaw: updatedAtRaw,
        network: network,
        version: version
      }
    };
  }

  /*
   * Classify a snapshot's age. "future" means the timestamp is more than five
   * minutes ahead of the visitor's clock; such a snapshot is not called fresh.
   */
  function classifyFreshness(updatedAtMs, nowMs, staleAfterMs) {
    var ageMs = nowMs - updatedAtMs;
    if (!Number.isFinite(ageMs)) {
      return { state: "stale", ageMs: null };
    }
    if (ageMs > staleAfterMs) {
      return { state: "stale", ageMs: ageMs };
    }
    if (ageMs < -MAX_FUTURE_SKEW_MS) {
      return { state: "future", ageMs: ageMs };
    }
    return { state: "fresh", ageMs: ageMs };
  }

  function formatUtc(ms) {
    var date = new Date(ms);
    if (!Number.isFinite(date.getTime())) {
      return "";
    }
    return date.toISOString().replace("T", " ").replace(/\.\d{3}Z$/, " UTC");
  }

  function formatLocal(ms) {
    var date = new Date(ms);
    if (!Number.isFinite(date.getTime())) {
      return "";
    }
    try {
      return date.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "medium" });
    } catch (error) {
      return date.toString();
    }
  }

  function formatCount(value) {
    try {
      return new Intl.NumberFormat().format(value);
    } catch (error) {
      return String(value);
    }
  }

  function describeDuration(ms) {
    var seconds = Math.round(ms / 1000);
    if (seconds >= 3600 && seconds % 3600 === 0) {
      var hours = seconds / 3600;
      return hours + (hours === 1 ? " hour" : " hours");
    }
    if (seconds >= 60 && seconds % 60 === 0) {
      var minutes = seconds / 60;
      return minutes + (minutes === 1 ? " minute" : " minutes");
    }
    return seconds + (seconds === 1 ? " second" : " seconds");
  }

  function formatAge(ageMs) {
    if (typeof ageMs !== "number" || !Number.isFinite(ageMs)) {
      return "";
    }
    var magnitude = Math.abs(ageMs);
    if (magnitude < 45000) {
      return "just now";
    }
    var direction = ageMs < 0 ? 1 : -1;
    try {
      if (typeof Intl !== "undefined" && typeof Intl.RelativeTimeFormat === "function") {
        var formatter = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });
        if (magnitude < 3600000) {
          return formatter.format(direction * Math.round(magnitude / 60000), "minute");
        }
        if (magnitude < 86400000) {
          return formatter.format(direction * Math.round(magnitude / 3600000), "hour");
        }
        return formatter.format(direction * Math.round(magnitude / 86400000), "day");
      }
    } catch (error) {
      /* fall through to plain wording */
    }
    if (magnitude < 3600000) {
      return Math.round(magnitude / 60000) + " minutes old";
    }
    if (magnitude < 86400000) {
      return Math.round(magnitude / 3600000) + " hours old";
    }
    return Math.round(magnitude / 86400000) + " days old";
  }

  if (typeof module !== "undefined" && module.exports) {
    module.exports = {
      DEFAULTS: DEFAULTS,
      HEALTH_VALUES: HEALTH_VALUES,
      MAX_RESPONSE_CHARS: MAX_RESPONSE_CHARS,
      MAX_FUTURE_SKEW_MS: MAX_FUTURE_SKEW_MS,
      TIMEOUT_MIN_MS: TIMEOUT_MIN_MS,
      TIMEOUT_MAX_MS: TIMEOUT_MAX_MS,
      STALE_MIN_MS: STALE_MIN_MS,
      STALE_MAX_MS: STALE_MAX_MS,
      REFRESH_MIN_MS: REFRESH_MIN_MS,
      REFRESH_MAX_MS: REFRESH_MAX_MS,
      clampDuration: clampDuration,
      readRefreshInterval: readRefreshInterval,
      resolveEndpoint: resolveEndpoint,
      validatePayload: validatePayload,
      classifyFreshness: classifyFreshness,
      formatUtc: formatUtc,
      formatLocal: formatLocal,
      formatAge: formatAge,
      describeDuration: describeDuration
    };
  }

  /* ---------- Browser page controller ---------- */

  if (typeof document === "undefined" || typeof window === "undefined") {
    return;
  }

  function initStatusPage() {
    var root = document.querySelector("[data-status-page]");
    if (!root) {
      return;
    }
    var raw = (window.KOSTACON_CONFIG && typeof window.KOSTACON_CONFIG === "object") ? window.KOSTACON_CONFIG : {};
    var config = {
      statusEndpoint: typeof raw.statusEndpoint === "string" ? raw.statusEndpoint : "",
      timeoutMs: clampDuration(raw.statusTimeoutMs, DEFAULTS.statusTimeoutMs, TIMEOUT_MIN_MS, TIMEOUT_MAX_MS),
      staleAfterMs: clampDuration(raw.statusStaleAfterMs, DEFAULTS.statusStaleAfterMs, STALE_MIN_MS, STALE_MAX_MS),
      refreshMs: readRefreshInterval(raw.statusRefreshMs)
    };

    var els = {
      panel: document.getElementById("status-panel"),
      pill: document.getElementById("status-pill"),
      heading: document.getElementById("status-heading"),
      detail: document.getElementById("status-detail"),
      refresh: document.getElementById("status-refresh"),
      refreshNote: document.getElementById("status-refresh-note"),
      announcer: document.getElementById("status-announcer"),
      metrics: document.getElementById("status-metrics"),
      height: document.getElementById("metric-height"),
      peers: document.getElementById("metric-peer-count"),
      sync: document.getElementById("metric-sync"),
      health: document.getElementById("metric-health"),
      updated: document.getElementById("metric-updated"),
      updatedExtra: document.getElementById("metric-updated-extra"),
      checked: document.getElementById("metric-checked"),
      sourceEndpoint: document.getElementById("source-endpoint"),
      sourceTimeout: document.getElementById("source-timeout"),
      sourceStale: document.getElementById("source-stale"),
      sourceRefresh: document.getElementById("source-refresh"),
      sourceVersionRow: document.getElementById("source-version-row"),
      sourceVersion: document.getElementById("source-version")
    };

    if (!els.panel || !els.pill || !els.heading || !els.detail || !els.refresh || !els.metrics) {
      return;
    }

    var metricElements = [els.height, els.peers, els.sync, els.health, els.updated, els.checked].filter(Boolean);
    var runtime = {
      requestId: 0,
      abort: null,
      refreshTimer: null,
      lastSuccessAt: null,
      lastAttemptAt: null,
      lastAnnouncement: "",
      announceTimer: null,
      endpointKind: "",
      state: ""
    };

    function announce(message, force) {
      if (!els.announcer) {
        return;
      }
      if (!force && message === runtime.lastAnnouncement) {
        return;
      }
      runtime.lastAnnouncement = message;
      if (runtime.announceTimer !== null) {
        window.clearTimeout(runtime.announceTimer);
      }
      els.announcer.textContent = "";
      runtime.announceTimer = window.setTimeout(function () {
        runtime.announceTimer = null;
        els.announcer.textContent = message;
      }, 60);
    }

    function setBusy(busy) {
      els.panel.setAttribute("aria-busy", busy ? "true" : "false");
      els.metrics.setAttribute("aria-busy", busy ? "true" : "false");
    }

    function setStatusView(state, pillLabel, tone, heading, detail, manual) {
      runtime.state = state;
      els.panel.setAttribute("data-state", state);
      els.panel.setAttribute("data-tone", tone);
      els.pill.textContent = pillLabel;
      els.pill.setAttribute("data-tone", tone);
      els.heading.textContent = heading;
      els.detail.textContent = detail;
      if (state !== "loading") {
        announce(pillLabel + ". " + heading, !!manual);
      }
    }

    function clearMetrics() {
      metricElements.forEach(function (element) {
        element.textContent = "—";
        element.removeAttribute("datetime");
        element.removeAttribute("data-health");
      });
      if (els.updatedExtra) {
        els.updatedExtra.textContent = "";
      }
      els.metrics.setAttribute("data-empty", "true");
      els.metrics.removeAttribute("data-freshness");
    }

    function showMetrics(data, freshness, checkedAt) {
      if (els.height) {
        els.height.textContent = formatCount(data.chainHeight);
      }
      if (els.peers) {
        els.peers.textContent = formatCount(data.peerCount);
      }
      if (els.sync) {
        els.sync.textContent = data.synced ? "Synced" : "Syncing";
      }
      if (els.health) {
        els.health.textContent = HEALTH_LABELS[data.health] || data.health;
        els.health.setAttribute("data-health", data.health);
      }
      if (els.updated) {
        els.updated.textContent = formatUtc(data.updatedAt);
        els.updated.setAttribute("datetime", new Date(data.updatedAt).toISOString());
      }
      if (els.updatedExtra) {
        var parts = ["Local time: " + formatLocal(data.updatedAt)];
        var ageText = formatAge(freshness.ageMs);
        if (ageText) {
          parts.push(ageText);
        }
        els.updatedExtra.textContent = parts.join(" · ");
      }
      if (els.checked) {
        els.checked.textContent = formatLocal(checkedAt);
      }
      els.metrics.setAttribute("data-empty", "false");
      els.metrics.setAttribute("data-freshness", freshness.state);
    }

    function updateSourceMeta(data, endpoint) {
      if (els.sourceEndpoint) {
        if (endpoint.kind === "ok") {
          els.sourceEndpoint.textContent = endpoint.url;
        } else if (endpoint.kind === "invalid") {
          els.sourceEndpoint.textContent = "Invalid: " + endpoint.reason;
        } else {
          els.sourceEndpoint.textContent = "Not configured (statusEndpoint is empty in assets/config.js)";
        }
      }
      if (els.sourceTimeout) {
        els.sourceTimeout.textContent = describeDuration(config.timeoutMs);
      }
      if (els.sourceStale) {
        els.sourceStale.textContent = describeDuration(config.staleAfterMs);
      }
      if (els.sourceRefresh) {
        els.sourceRefresh.textContent = config.refreshMs === 0
          ? "Off (manual refresh only)"
          : "Every " + describeDuration(config.refreshMs);
      }
      if (els.sourceVersionRow && els.sourceVersion) {
        if (data && data.version) {
          els.sourceVersion.textContent = data.version;
          els.sourceVersionRow.hidden = false;
        } else {
          els.sourceVersion.textContent = "";
          els.sourceVersionRow.hidden = true;
        }
      }
    }

    function clearRefreshTimer() {
      if (runtime.refreshTimer !== null) {
        window.clearTimeout(runtime.refreshTimer);
        runtime.refreshTimer = null;
      }
    }

    function scheduleNextRefresh() {
      clearRefreshTimer();
      if (config.refreshMs < REFRESH_MIN_MS || runtime.endpointKind !== "ok") {
        return;
      }
      runtime.refreshTimer = window.setTimeout(function () {
        runtime.refreshTimer = null;
        refresh(false);
      }, config.refreshMs);
    }

    function refresh(manual) {
      clearRefreshTimer();
      var endpoint = resolveEndpoint(config.statusEndpoint, window.location.href);
      runtime.endpointKind = endpoint.kind;
      runtime.lastAttemptAt = Date.now();

      if (endpoint.kind !== "ok") {
        if (runtime.abort) {
          try {
            runtime.abort.abort();
          } catch (error) {
            /* ignore */
          }
          runtime.abort = null;
        }
        runtime.requestId += 1;
        clearMetrics();
        updateSourceMeta(null, endpoint);
        setBusy(false);
        els.refresh.disabled = true;
        if (endpoint.kind === "missing") {
          els.refreshNote.textContent = "Auto-refresh: not active — no endpoint configured.";
          setStatusView(
            "not_configured",
            "Not configured",
            "muted",
            "Monitoring endpoint not configured",
            "No public testnet status endpoint is configured for this site, so no live network values are shown. To enable this page, set statusEndpoint in assets/config.js; the expected JSON contract is listed below and in website/README.md.",
            manual
          );
        } else {
          els.refreshNote.textContent = "Auto-refresh: not active — fix statusEndpoint first.";
          setStatusView(
            "misconfigured",
            "Configuration error",
            "warn",
            "Status endpoint is misconfigured",
            "statusEndpoint in assets/config.js cannot be used: " + endpoint.reason + " No live values are shown.",
            manual
          );
        }
        return;
      }

      if (typeof window.fetch !== "function") {
        clearMetrics();
        updateSourceMeta(null, endpoint);
        setBusy(false);
        els.refresh.disabled = false;
        els.refreshNote.textContent = "Auto-refresh: not active — fetch API unavailable.";
        setStatusView(
          "unavailable",
          "Unavailable",
          "danger",
          "Testnet status is unavailable",
          "This browser does not support the fetch API, so the configured monitoring endpoint cannot be queried. No live values are shown.",
          manual
        );
        return;
      }

      if (runtime.abort) {
        try {
          runtime.abort.abort();
        } catch (error) {
          /* ignore */
        }
      }
      runtime.requestId += 1;
      var requestId = runtime.requestId;
      var controller = (typeof AbortController === "function") ? new AbortController() : null;
      runtime.abort = controller;

      clearMetrics();
      updateSourceMeta(null, endpoint);
      setBusy(true);
      els.refresh.disabled = true;
      els.refreshNote.textContent = config.refreshMs === 0
        ? "Auto-refresh: off (manual refresh only)."
        : "Auto-refresh: every " + describeDuration(config.refreshMs) + ".";
      setStatusView(
        "loading",
        "Checking…",
        "muted",
        "Loading testnet status…",
        "Contacting the configured monitoring endpoint. A response is required within " + describeDuration(config.timeoutMs) + ".",
        false
      );

      var timedOut = false;
      var timeoutMs = config.timeoutMs;
      var timeoutTimer = window.setTimeout(function () {
        timedOut = true;
        if (controller) {
          try {
            controller.abort();
          } catch (error) {
            /* ignore */
          }
        }
      }, timeoutMs);

      function makeError(code, message, status) {
        var error = new Error(message);
        error.code = code;
        if (typeof status === "number") {
          error.status = status;
        }
        return error;
      }

      function guardWithSoftTimeout(promise) {
        if (controller) {
          return promise;
        }
        return new Promise(function (resolve, reject) {
          var settled = false;
          var softTimer = window.setTimeout(function () {
            if (settled) {
              return;
            }
            settled = true;
            timedOut = true;
            reject(makeError("timeout", "The request timed out."));
          }, timeoutMs);
          promise.then(function (value) {
            if (settled) {
              return;
            }
            settled = true;
            window.clearTimeout(softTimer);
            resolve(value);
          }, function (error) {
            if (settled) {
              return;
            }
            settled = true;
            window.clearTimeout(softTimer);
            reject(error);
          });
        });
      }

      function requestStatus() {
        var options = {
          method: "GET",
          credentials: "omit",
          cache: "no-store",
          redirect: "follow",
          headers: { "Accept": "application/json" }
        };
        if (controller) {
          options.signal = controller.signal;
        }
        return guardWithSoftTimeout(window.fetch(endpoint.url, options)).then(function (response) {
          if (!response.ok) {
            throw makeError("http", "The endpoint responded with HTTP " + response.status + ".", response.status);
          }
          var declaredLength = response.headers.get("content-length");
          if (declaredLength !== null && Number(declaredLength) > MAX_RESPONSE_CHARS) {
            throw makeError("too_large", "The response is too large.");
          }
          return guardWithSoftTimeout(response.text());
        }).then(function (text) {
          if (text.length > MAX_RESPONSE_CHARS) {
            throw makeError("too_large", "The response is too large.");
          }
          return text;
        });
      }

      function stillCurrent() {
        return requestId === runtime.requestId;
      }

      function renderUnavailable(reason, manualFlag) {
        clearMetrics();
        var extra = runtime.lastSuccessAt
          ? " Last successful check: " + formatLocal(runtime.lastSuccessAt) + "."
          : "";
        setStatusView(
          "unavailable",
          "Unavailable",
          "danger",
          "Testnet status is unavailable",
          reason + extra + " No live values are shown.",
          manualFlag
        );
      }

      function renderInvalid(message, manualFlag) {
        clearMetrics();
        setStatusView(
          "invalid",
          "Invalid data",
          "danger",
          "Status data could not be read",
          message + " No values are shown rather than guessing; compare the endpoint with the contract below.",
          manualFlag
        );
      }

      function renderSuccess(data, manualFlag) {
        var now = Date.now();
        runtime.lastSuccessAt = now;
        var freshness = classifyFreshness(data.updatedAt, now, config.staleAfterMs);
        showMetrics(data, freshness, now);
        updateSourceMeta(data, endpoint);

        if (freshness.state === "stale") {
          setStatusView(
            "stale",
            "Stale snapshot",
            "warn",
            "Showing a stale testnet snapshot",
            "The newest snapshot is older than " + describeDuration(config.staleAfterMs) + " (last updated " + formatUtc(data.updatedAt) + "). The monitor may have stopped publishing, so treat these values as historical rather than current.",
            manualFlag
          );
        } else if (freshness.state === "future") {
          setStatusView(
            "clock_skew",
            "Clock mismatch",
            "warn",
            "Snapshot timestamp is in the future",
            "The snapshot's updated_at is more than 5 minutes ahead of this device's clock. Check the time on this device and on the monitor; the values shown are what the monitor published.",
            manualFlag
          );
        } else if (data.health === "down") {
          setStatusView(
            "reported_down",
            "Reported down",
            "danger",
            "The testnet monitor reports the network as down",
            "The monitoring endpoint is reachable and published a fresh snapshot, but it reports health \"down\". The values shown are what the monitor reported.",
            manualFlag
          );
        } else if (data.health === "degraded") {
          setStatusView(
            "degraded",
            "Degraded",
            "warn",
            "The testnet monitor reports degraded health",
            "A fresh snapshot was received, but the monitor reports health \"degraded\". The values shown are what the monitor reported.",
            manualFlag
          );
        } else {
          setStatusView(
            "live",
            "Live snapshot",
            "ok",
            "Testnet snapshot received",
            "A fresh snapshot was published by the monitoring endpoint. Values are shown as reported; last checked " + formatLocal(now) + ".",
            manualFlag
          );
        }
      }

      requestStatus().then(function (text) {
        if (!stillCurrent()) {
          return;
        }
        var payload;
        try {
          payload = JSON.parse(text);
        } catch (error) {
          renderInvalid("The monitoring endpoint returned a response that is not valid JSON (it may be an HTML error page or an empty body).", manual);
          return;
        }
        var result = validatePayload(payload);
        if (!result.ok) {
          renderInvalid("The monitoring endpoint returned data that does not match the status contract (schema 1): " + result.errors.join(" "), manual);
          return;
        }
        renderSuccess(result.data, manual);
      }).catch(function (error) {
        if (!stillCurrent()) {
          return;
        }
        if (error && error.code === "too_large") {
          renderInvalid("The monitoring endpoint response was larger than 64 KiB, the maximum size this page accepts.", manual);
        } else if (timedOut || (error && error.code === "timeout")) {
          renderUnavailable("The monitoring endpoint did not respond within " + describeDuration(config.timeoutMs) + ".", manual);
        } else if (error && error.code === "http") {
          renderUnavailable("The monitoring endpoint responded with HTTP " + error.status + ".", manual);
        } else {
          renderUnavailable("The monitoring endpoint could not be reached. It may be offline, or the request may have been blocked by CORS, mixed-content rules or this site's Content-Security-Policy.", manual);
        }
      }).then(function () {
        window.clearTimeout(timeoutTimer);
        if (!stillCurrent()) {
          return;
        }
        runtime.abort = null;
        els.refresh.disabled = false;
        setBusy(false);
        scheduleNextRefresh();
      });
    }

    updateSourceMeta(null, resolveEndpoint(config.statusEndpoint, window.location.href));
    els.refresh.addEventListener("click", function () {
      refresh(true);
    });
    document.addEventListener("visibilitychange", function () {
      if (document.hidden) {
        return;
      }
      if (config.refreshMs >= REFRESH_MIN_MS && runtime.endpointKind === "ok" && runtime.refreshTimer !== null && runtime.lastAttemptAt !== null) {
        if (Date.now() - runtime.lastAttemptAt >= config.refreshMs) {
          refresh(false);
        }
      }
    });
    refresh(false);
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initStatusPage);
  } else {
    initStatusPage();
  }
})();
