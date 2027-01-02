"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const status = require("../assets/status.js");

const BASE_HTTPS = "https://get.kostacon.org/status.html";
const NOW = Date.parse("2027-01-02T04:00:00Z");

function validPayload(overrides) {
  return Object.assign({
    schema: 1,
    network: "testnet",
    version: "0.8.0",
    chain_height: 12345,
    peer_count: 3,
    synced: true,
    health: "ok",
    updated_at: "2027-01-02T03:59:00Z"
  }, overrides || {});
}

function without(payload, key) {
  const copy = Object.assign({}, payload);
  delete copy[key];
  return copy;
}

function rejects(payload, fragment) {
  const result = status.validatePayload(payload);
  assert.equal(result.ok, false, "expected rejection for " + JSON.stringify(payload));
  assert.ok(Array.isArray(result.errors) && result.errors.length > 0, "expected error messages");
  if (fragment) {
    assert.ok(result.errors.join(" ").includes(fragment), "expected error containing " + fragment + ", got: " + result.errors.join(" "));
  }
}

test("accepts a complete schema 1 payload and normalises it", () => {
  const result = status.validatePayload(validPayload({ health: "OK" }));
  assert.equal(result.ok, true);
  assert.equal(result.data.chainHeight, 12345);
  assert.equal(result.data.peerCount, 3);
  assert.equal(result.data.synced, true);
  assert.equal(result.data.health, "ok");
  assert.equal(result.data.network, "testnet");
  assert.equal(result.data.version, "0.8.0");
  assert.equal(result.data.updatedAt, Date.parse("2027-01-02T03:59:00Z"));
});

test("schema, network and version are optional", () => {
  const payload = without(without(without(validPayload(), "schema"), "network"), "version");
  const result = status.validatePayload(payload);
  assert.equal(result.ok, true);
  assert.equal(result.data.network, null);
  assert.equal(result.data.version, null);
});

test("unknown extra fields are ignored", () => {
  const result = status.validatePayload(validPayload({ extra: "ignored", nested: { a: 1 } }));
  assert.equal(result.ok, true);
});

test("rejects payloads that are not JSON objects", () => {
  for (const value of [null, [], "text", 42, true]) {
    rejects(value);
  }
});

test("rejects a schema other than the number 1", () => {
  rejects(validPayload({ schema: 2 }), "schema must be the number 1");
  rejects(validPayload({ schema: "1" }), "schema must be the number 1");
  rejects(validPayload({ schema: 0 }), "schema must be the number 1");
  assert.equal(status.validatePayload(validPayload({ schema: 1 })).ok, true);
});

test("rejects missing or invalid chain_height and peer_count", () => {
  rejects(without(validPayload(), "chain_height"), "chain_height is missing");
  rejects(without(validPayload(), "peer_count"), "peer_count is missing");
  for (const value of [-1, 1.5, "12", null, true, Number.MAX_SAFE_INTEGER + 1]) {
    rejects(validPayload({ chain_height: value }), "chain_height must be a non-negative integer");
    rejects(validPayload({ peer_count: value }), "peer_count must be a non-negative integer");
  }
  assert.equal(status.validatePayload(validPayload({ chain_height: 0, peer_count: 0 })).ok, true);
  assert.equal(status.validatePayload(validPayload({ chain_height: Number.MAX_SAFE_INTEGER })).ok, true);
});

test("requires synced to be a boolean", () => {
  for (const value of ["true", 1, 0, null, undefined]) {
    rejects(validPayload({ synced: value }), "synced must be true or false");
  }
  assert.equal(status.validatePayload(validPayload({ synced: false })).ok, true);
});

test("accepts only ok, degraded or down for health", () => {
  for (const value of ["ok", "OK", " degraded ", "Down"]) {
    assert.equal(status.validatePayload(validPayload({ health: value })).ok, true);
  }
  assert.equal(status.validatePayload(validPayload({ health: " DOWN " })).data.health, "down");
  for (const value of ["healthy", "", "ok!", null, 1, undefined]) {
    rejects(validPayload({ health: value }), "health must be one of");
  }
});

test("requires updated_at as an ISO 8601 timestamp with a timezone", () => {
  rejects(without(validPayload(), "updated_at"), "updated_at is missing");
  rejects(validPayload({ updated_at: "2027-01-02T03:59:00" }), "timezone");
  rejects(validPayload({ updated_at: "2027-01-02 03:59:00Z" }), "ISO 8601");
  rejects(validPayload({ updated_at: "not-a-date" }), "ISO 8601");
  rejects(validPayload({ updated_at: 1800000000 }), "ISO 8601");
  rejects(validPayload({ updated_at: "2027-13-40T99:99:99Z" }), "not a valid date-time");
  const lowercaseZ = status.validatePayload(validPayload({ updated_at: "2027-01-02T03:59:00z" }));
  assert.equal(lowercaseZ.ok, true);
  assert.equal(lowercaseZ.data.updatedAt, Date.parse("2027-01-02T03:59:00Z"));
  const offset = status.validatePayload(validPayload({ updated_at: "2027-01-02T05:59:00+02:00" }));
  assert.equal(offset.ok, true);
  assert.equal(offset.data.updatedAt, Date.parse("2027-01-02T03:59:00Z"));
  const millis = status.validatePayload(validPayload({ updated_at: "2027-01-02T03:59:00.123Z" }));
  assert.equal(millis.ok, true);
  assert.equal(millis.data.updatedAt, Date.parse("2027-01-02T03:59:00.123Z"));
});

test("rejects networks other than testnet", () => {
  rejects(validPayload({ network: "mainnet" }), "network must be");
  rejects(validPayload({ network: null }), "network must be");
  rejects(validPayload({ network: 7 }), "network must be");
  assert.equal(status.validatePayload(validPayload({ network: "TESTNET" })).data.network, "testnet");
});

test("rejects invalid optional version values", () => {
  for (const value of [8, "", "   ", null, "x".repeat(65), "0.8.0\n"]) {
    rejects(validPayload({ version: value }), "version must be");
  }
  assert.equal(status.validatePayload(validPayload({ version: " 0.8.0 " })).data.version, "0.8.0");
  assert.equal(status.validatePayload(validPayload({ version: "x".repeat(64) })).data.version.length, 64);
});

test("collects several contract violations in one response", () => {
  const result = status.validatePayload({ health: "maybe" });
  assert.equal(result.ok, false);
  const joined = result.errors.join(" ");
  for (const field of ["chain_height", "peer_count", "synced", "health", "updated_at"]) {
    assert.ok(joined.includes(field), "expected " + field + " in errors: " + joined);
  }
});

test("classifies snapshot freshness", () => {
  const staleAfter = 15 * 60 * 1000;
  assert.equal(status.classifyFreshness(NOW - 60 * 1000, NOW, staleAfter).state, "fresh");
  assert.equal(status.classifyFreshness(NOW - staleAfter, NOW, staleAfter).state, "fresh");
  assert.equal(status.classifyFreshness(NOW - staleAfter - 1, NOW, staleAfter).state, "stale");
  assert.equal(status.classifyFreshness(NOW + 4 * 60 * 1000, NOW, staleAfter).state, "fresh");
  assert.equal(status.classifyFreshness(NOW + 6 * 60 * 1000, NOW, staleAfter).state, "future");
  assert.equal(status.classifyFreshness(NOW - 8 * 24 * 3600 * 1000, NOW, staleAfter).state, "stale");
  assert.equal(status.classifyFreshness(NaN, NOW, staleAfter).state, "stale");
});

test("resolves relative and absolute status endpoints", () => {
  assert.deepEqual(status.resolveEndpoint("", BASE_HTTPS), { kind: "missing" });
  assert.deepEqual(status.resolveEndpoint("   ", BASE_HTTPS), { kind: "missing" });
  assert.deepEqual(status.resolveEndpoint(null, BASE_HTTPS), { kind: "missing" });
  assert.deepEqual(status.resolveEndpoint("status.json", BASE_HTTPS), {
    kind: "ok", url: "https://get.kostacon.org/status.json", sameOrigin: true
  });
  assert.deepEqual(status.resolveEndpoint("/api/status.json", BASE_HTTPS), {
    kind: "ok", url: "https://get.kostacon.org/api/status.json", sameOrigin: true
  });
  assert.deepEqual(status.resolveEndpoint("  https://monitor.example/status.json ", BASE_HTTPS), {
    kind: "ok", url: "https://monitor.example/status.json", sameOrigin: false
  });
});

test("rejects unusable status endpoints", () => {
  assert.equal(status.resolveEndpoint("javascript:alert(1)", BASE_HTTPS).kind, "invalid");
  assert.equal(status.resolveEndpoint("data:application/json,{}", BASE_HTTPS).kind, "invalid");
  assert.equal(status.resolveEndpoint("ftp://example.com/status.json", BASE_HTTPS).kind, "invalid");
  assert.equal(status.resolveEndpoint("https://user:secret@example.com/status.json", BASE_HTTPS).kind, "invalid");
  const mixed = status.resolveEndpoint("http://monitor.example/status.json", BASE_HTTPS);
  assert.equal(mixed.kind, "invalid");
  assert.ok(mixed.reason.includes("mixed content"));
});

test("allows loopback http endpoints for local preview", () => {
  assert.equal(status.resolveEndpoint("http://127.0.0.1:8787/status.json", BASE_HTTPS).kind, "ok");
  assert.equal(status.resolveEndpoint("http://localhost:8787/status.json", BASE_HTTPS).kind, "ok");
  assert.equal(status.resolveEndpoint("http://localhost:8787/status.json", "http://localhost:8000/status.html").kind, "ok");
  assert.equal(status.resolveEndpoint("status.json", "http://localhost:8000/status.html").kind, "ok");
});

test("clamps timing configuration and keeps explicit 0 for auto-refresh off", () => {
  assert.equal(status.clampDuration(undefined, 8000, 1000, 60000), 8000);
  assert.equal(status.clampDuration(10, 8000, 1000, 60000), 1000);
  assert.equal(status.clampDuration(999999, 8000, 1000, 60000), 60000);
  assert.equal(status.clampDuration("5000", 8000, 1000, 60000), 8000);
  assert.equal(status.readRefreshInterval(undefined), 60000);
  assert.equal(status.readRefreshInterval(null), 60000);
  assert.equal(status.readRefreshInterval("off"), 60000);
  assert.equal(status.readRefreshInterval(0), 0);
  assert.equal(status.readRefreshInterval(-5), 0);
  assert.equal(status.readRefreshInterval(5000), 15000);
  assert.equal(status.readRefreshInterval(600000), 600000);
  assert.equal(status.readRefreshInterval(99999999), 3600000);
});

test("formats UTC timestamps and durations without locale dependence", () => {
  assert.equal(status.formatUtc(Date.parse("2027-01-02T03:54:53Z")), "2027-01-02 03:54:53 UTC");
  assert.equal(status.formatUtc(Date.parse("2027-01-02T03:54:53.250Z")), "2027-01-02 03:54:53 UTC");
  assert.equal(status.formatUtc(NaN), "");
  assert.equal(status.formatLocal(NaN), "");
  assert.equal(status.describeDuration(1000), "1 second");
  assert.equal(status.describeDuration(8000), "8 seconds");
  assert.equal(status.describeDuration(60000), "1 minute");
  assert.equal(status.describeDuration(900000), "15 minutes");
  assert.equal(status.describeDuration(3600000), "1 hour");
  assert.equal(status.describeDuration(7200000), "2 hours");
  assert.equal(status.formatAge(30000), "just now");
  assert.ok(status.formatAge(120000).length > 0);
  assert.ok(status.formatAge(-8 * 24 * 3600 * 1000).length > 0);
});
