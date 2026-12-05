"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const http = require("node:http");
const os = require("node:os");
const path = require("node:path");
const { after, before, test } = require("node:test");
const {
  collectAuthState,
  appendDiagnosticLog,
  classifyChildExit,
  createQueuedPoller,
  exchangeApiOperatorCookie,
  isOnlyOwnedListener,
  makeExitDiagnostic,
  MAX_DIAGNOSTIC_LOG_BYTES,
  parseLaunchUrl,
  sanitizeConsoleLine,
  writeStatus,
} = require("./dsh_auth_monitor.cjs");

let server;
let origin;
let host;
let seenMethods;
let failAccount = false;
let mismatchMethod = null;
let configuredValue = true;
let exchangeCookieVersion = 2;

before(async () => {
  seenMethods = [];
  server = http.createServer(async (req, res) => {
    if (req.method === "GET" && req.url === "/connect?token=abcdefghijklmnopqrstuvwx&interactions=none") {
      res.writeHead(302, { location: "./api/remote.mux", "set-cookie": `dsh-auth-test=v${exchangeCookieVersion}.eyJ0ZXN0IjoiZXhhbXBsZSJ9.signaturepart; HttpOnly; SameSite=Strict` });
      res.end();
      return;
    }
    if (req.method !== "POST" || !req.url.startsWith("/api/")) {
      res.writeHead(404).end();
      return;
    }
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const request = JSON.parse(Buffer.concat(chunks).toString("utf8"));
    seenMethods.push(request.method);
    const values = {
      "llm/listConfigurableProviders": [
        { provider: "other-provider", settingsNs: "other", settingsPath: [] },
        { provider: "deepseek-official", settingsNs: "profile-specific-namespace", settingsPath: ["providers", "deepseek"] },
      ],
      "settings/describe": {
        namespaces: [{ ns: "profile-specific-namespace", value: { providers: { deepseek: { apiKeyEnv: "credential-ref-test-only" } } } }],
      },
      "credentials/describe": { "credential-ref-test-only": { configured: configuredValue, writable: false } },
      "account/getState": { status: "credential-stored", links: { usageUrl: "https://example.invalid", topUpUrl: "https://example.invalid" }, attempt: null },
    };
    if (request.type !== "client-request" || !request.rpcId || !request.payload?.args || Array.isArray(request.payload.args) || typeof request.payload.args !== "object") {
      res.writeHead(400).end();
      return;
    }
    if (request.method === "credentials/describe" && JSON.stringify(request.payload.args) !== JSON.stringify({ refs: ["credential-ref-test-only"] })) {
      res.writeHead(400).end();
      return;
    }
    if (request.method === "account/getState" && failAccount) {
      res.writeHead(500, { "content-type": "application/json" });
      res.end(JSON.stringify({ type: "server-response", rpcId: request.rpcId, result: { ok: false, error: { code: "mock", message: "redacted", details: {} } } }));
      return;
    }
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ type: "server-response", rpcId: request.method === mismatchMethod ? "wrong-id" : request.rpcId, result: { ok: true, value: values[request.method] } }));
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  origin = `http://127.0.0.1:${address.port}`;
  host = `127.0.0.1:${address.port}`;
});

after(async () => {
  await new Promise((resolve) => server.close(resolve));
});

test("launch URL accepts one token from loopback only", () => {
  assert.equal(parseLaunchUrl("dsh web: http://127.0.0.1:3080/?token=abcdefghijklmnopqrstuvwx")?.token, "abcdefghijklmnopqrstuvwx");
  assert.equal(parseLaunchUrl("http://example.com/?token=abcdefghijklmnopqrstuvwx"), null);
  assert.equal(parseLaunchUrl("http://127.0.0.1:3080/?token=abcdefghijklmnopqrstuvwx&token=abcdefghijklmnopqrstuvwx"), null);
  assert.equal(parseLaunchUrl("ftp://127.0.0.1:3080/?token=abcdefghijklmnopqrstuvwx"), null);
});

test("console diagnostics redact the launch token", () => {
  const safe = sanitizeConsoleLine("dsh web: http://127.0.0.1:3080/?token=abcdefghijklmnopqrstuvwx");
  assert.match(safe, /token=\[redacted\]/u);
  assert.doesNotMatch(safe, /abcdefghijklmnopqrstuvwx/u);
  const safeReference = sanitizeConsoleLine("missing DEEPSEEK_API_KEY credential-ref-test-only", new Set(["credential-ref-test-only"]));
  assert.doesNotMatch(safeReference, /DEEPSEEK_API_KEY|credential-ref-test-only/u);
});

test("exit diagnostics distinguish spawn failure, clean exit, failure, signal, and unknown", () => {
  assert.equal(classifyChildExit({ spawnError: new Error("missing") }), "spawn_failed");
  assert.equal(classifyChildExit({ code: 0, signal: null }), "exited_successfully");
  assert.equal(classifyChildExit({ code: 2, signal: null }), "exited_with_error");
  assert.equal(classifyChildExit({ code: null, signal: "SIGTERM" }), "terminated_by_signal");
  assert.equal(classifyChildExit({ code: null, signal: null }), "exit_unknown");
  const diagnostic = makeExitDiagnostic({ executable: "node.exe", args: ["dsh", "web"] }, {
    code: 1,
    signal: null,
    error: "failed: http://127.0.0.1:3080/?token=abcdefghijklmnopqrstuvwx",
  });
  assert.equal(diagnostic.outcome, "exited_with_error");
  assert.match(diagnostic.error, /token=\[redacted\]/u);
  assert.doesNotMatch(diagnostic.error, /abcdefghijklmnopqrstuvwx/u);
});

test("diagnostic log redacts secrets and stays within its byte limit", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dsh-diagnostic-test-"));
  const file = path.join(dir, "dsh-web-startup.log");
  try {
    assert.equal(appendDiagnosticLog(file, "http://127.0.0.1:3080/?token=abcdefghijklmnopqrstuvwx"), true);
    assert.equal(appendDiagnosticLog(file, "DEEPSEEK_API_KEY=must-not-persist"), true);
    assert.equal(appendDiagnosticLog(file, "provider rejected key sk-abcdefghijklmnopqrstuvwxyz1234567890"), true);
    const initial = fs.readFileSync(file, "utf8");
    assert.doesNotMatch(initial, /abcdefghijklmnopqrstuvwx|must-not-persist|sk-abcdefghijklmnopqrstuvwxyz1234567890/u);
    assert.match(initial, /token=\[redacted\]/u);
    for (let index = 0; index < 32; index += 1) {
      assert.equal(appendDiagnosticLog(file, `large ${index} ${"x".repeat(8000)}`), true);
    }
    const saved = fs.readFileSync(file, "utf8");
    assert.ok(fs.statSync(file).size <= MAX_DIAGNOSTIC_LOG_BYTES);
    assert.doesNotMatch(saved, /abcdefghijklmnopqrstuvwx|must-not-persist/u);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("listener ownership is exclusive and persisted state contains only safe enums", () => {
  assert.equal(isOnlyOwnedListener([42], 42), true);
  assert.equal(isOnlyOwnedListener([42, 99], 42), false);
  assert.equal(isOnlyOwnedListener([99], 42), false);
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dsh-status-test-"));
  const file = path.join(dir, "status.json");
  writeStatus(file, {
    api_key_status: "configured", account_status: "credential_stored", web_status: "running",
    api_connection_status: "connected", token: "must-not-persist", credential_ref: "must-not-persist",
  });
  const saved = fs.readFileSync(file, "utf8");
  assert.match(saved, /"api_connection_status":"not_tested"/u);
  assert.doesNotMatch(saved, /must-not-persist|token|credential_ref|cookie/u);
  fs.rmSync(dir, { recursive: true, force: true });
});

test("a refresh arriving during an RPC poll is queued and runs after the active poll", async () => {
  let releaseFirst;
  let markStarted;
  const firstStarted = new Promise((resolve) => { markStarted = resolve; });
  const firstRelease = new Promise((resolve) => { releaseFirst = resolve; });
  let calls = 0;
  const poll = createQueuedPoller(async () => {
    calls += 1;
    if (calls === 1) {
      markStarted();
      await firstRelease;
    }
  });
  poll();
  await firstStarted;
  poll();
  poll();
  releaseFirst();
  await new Promise((resolve) => setImmediate(resolve));
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(calls, 2);
});

test("official local RPC reports API key and account state separately without returning credential reference", async () => {
  failAccount = false;
  seenMethods = [];
  exchangeCookieVersion = 2;
  const launch = { origin, host, token: "abcdefghijklmnopqrstuvwx" };
  const cookie = await exchangeApiOperatorCookie(launch);
  assert.match(cookie, /=v2\./u);
  const state = await collectAuthState(launch, cookie);
  assert.deepEqual(state, {
    api_key_status: "configured",
    account_status: "credential_stored",
    api_connection_status: "not_tested",
    web_status: "running",
    observed_at: state.observed_at,
  });
  assert.deepEqual(seenMethods.sort(), [
    "llm/listConfigurableProviders",
    "account/getState",
    "settings/describe",
    "credentials/describe",
  ].sort());
  assert.doesNotMatch(JSON.stringify(state), /credential-ref-test-only|signaturepart|abcdefghijklmnopqrstuvwx/u);
});

test("browser cookie is rejected for API operator exchange", async () => {
  exchangeCookieVersion = 1;
  const launch = { origin, host, token: "abcdefghijklmnopqrstuvwx" };
  await assert.rejects(exchangeApiOperatorCookie(launch), /cookie-invalid/u);
  exchangeCookieVersion = 2;
});

test("one local RPC failure does not discard the other state", async () => {
  failAccount = true;
  const launch = { origin, host, token: "abcdefghijklmnopqrstuvwx" };
  const cookie = await exchangeApiOperatorCookie(launch);
  const state = await collectAuthState(launch, cookie);
  assert.equal(state.api_key_status, "configured");
  assert.equal(state.account_status, "unknown");
  assert.equal(state.api_connection_status, "not_tested");
  assert.equal(state.web_status, "running");
  failAccount = false;
});

test("not-configured API key remains distinct from stored account credential", async () => {
  configuredValue = false;
  const launch = { origin, host, token: "abcdefghijklmnopqrstuvwx" };
  const cookie = await exchangeApiOperatorCookie(launch);
  const state = await collectAuthState(launch, cookie);
  assert.equal(state.api_key_status, "not_configured");
  assert.equal(state.account_status, "credential_stored");
  configuredValue = true;
});

test("RPC ID mismatch is rejected as unknown, not mapped to successful authentication", async () => {
  mismatchMethod = "account/getState";
  const launch = { origin, host, token: "abcdefghijklmnopqrstuvwx" };
  const cookie = await exchangeApiOperatorCookie(launch);
  const state = await collectAuthState(launch, cookie);
  assert.equal(state.api_key_status, "configured");
  assert.equal(state.account_status, "unknown");
  mismatchMethod = null;
});

test("buildDshWebArgs includes --host 127.0.0.1 and --no-open without duplicates", () => {
  const { buildDshWebArgs } = require("./dsh_auth_monitor.cjs");
  const args = buildDshWebArgs("C:\\Program Files\\dsh\\lib\\bin.js");
  assert.deepEqual(args, ["C:\\Program Files\\dsh\\lib\\bin.js", "web", "--host", "127.0.0.1", "--no-open"]);
  assert.equal(args.filter((a) => a === "--no-open").length, 1);
});

test("openUrlWithShellExecuteExW handles COM init/uninit, os_accepted, and GetLastError mapping", () => {
  const { openUrlWithShellExecuteExW, EXPECTED_SHELLEXECUTEINFOW_X64_SIZE } = require("./dsh_auth_monitor.cjs");
  const validUrl = "http://127.0.0.1:3080/?token=abcdefghijklmnopqrstuvwx";

  // 1. ffi unavailable
  assert.deepEqual(openUrlWithShellExecuteExW(validUrl, null), {
    status: "failed",
    error_code: "ffi_unavailable",
  });

  // 2. COM RPC_E_CHANGED_MODE (-2147417850) must NOT call ShellExecuteExW or CoUninitialize
  let shellCalled = false;
  let uninitCalled = false;
  const comFailFfi = {
    structSize: EXPECTED_SHELLEXECUTEINFOW_X64_SIZE,
    CoInitializeEx: () => -2147417850,
    CoUninitialize: () => { uninitCalled = true; },
    ShellExecuteExW: () => { shellCalled = true; return true; },
    GetLastError: () => 0,
  };
  assert.deepEqual(openUrlWithShellExecuteExW(validUrl, comFailFfi), {
    status: "failed",
    error_code: "com_initialization_failed",
  });
  assert.equal(shellCalled, false);
  assert.equal(uninitCalled, false);

  // 3. S_OK + ShellExecuteExW TRUE -> os_accepted + CoUninitialize called
  let capturedInfo = null;
  uninitCalled = false;
  const okFfi = {
    structSize: EXPECTED_SHELLEXECUTEINFOW_X64_SIZE,
    CoInitializeEx: () => 0,
    CoUninitialize: () => { uninitCalled = true; },
    ShellExecuteExW: (info) => { capturedInfo = info; return true; },
    GetLastError: () => 0,
  };
  assert.deepEqual(openUrlWithShellExecuteExW(validUrl, okFfi), {
    status: "os_accepted",
    error_code: null,
  });
  assert.equal(uninitCalled, true);
  assert.equal(capturedInfo.cbSize, EXPECTED_SHELLEXECUTEINFOW_X64_SIZE);
  assert.equal(capturedInfo.lpVerb, "open");
  assert.equal(capturedInfo.lpFile, validUrl);
  assert.equal(capturedInfo.lpParameters, null);
  assert.equal(capturedInfo.lpDirectory, null);

  // 4. ShellExecuteExW FALSE + ERROR_NO_ASSOCIATION (1155) -> no_url_association
  const noAssocFfi = { ...okFfi, ShellExecuteExW: () => false, GetLastError: () => 1155 };
  assert.deepEqual(openUrlWithShellExecuteExW(validUrl, noAssocFfi), {
    status: "failed",
    error_code: "no_url_association",
  });

  // 5. ShellExecuteExW FALSE + ERROR_ACCESS_DENIED (5) -> access_denied
  const deniedFfi = { ...okFfi, ShellExecuteExW: () => false, GetLastError: () => 5 };
  assert.deepEqual(openUrlWithShellExecuteExW(validUrl, deniedFfi), {
    status: "failed",
    error_code: "access_denied",
  });

  // 6. Non-loopback URL rejected before COM/ShellExecuteExW
  assert.deepEqual(openUrlWithShellExecuteExW("https://evil.example/?token=abcdefghijklmnopqrstuvwx", okFfi), {
    status: "failed",
    error_code: "unknown",
  });
});

test("acquireNamedMutex handles WAIT_OBJECT_0, WAIT_TIMEOUT, WAIT_ABANDONED, and WAIT_FAILED", () => {
  const {
    acquireNamedMutex,
    releaseNamedMutex,
    WAIT_OBJECT_0,
    WAIT_TIMEOUT,
    WAIT_ABANDONED,
    WAIT_FAILED,
  } = require("./dsh_auth_monitor.cjs");

  const fakeHandle = { id: 1 };
  let released = 0;
  let closed = 0;
  const makeFfi = (waitCode) => ({
    CreateMutexW: () => fakeHandle,
    WaitForSingleObject: () => waitCode,
    ReleaseMutex: () => { released += 1; return true; },
    CloseHandle: () => { closed += 1; return true; },
  });

  const acq = acquireNamedMutex("Local\\Test", makeFfi(WAIT_OBJECT_0));
  assert.equal(acq.outcome, "acquired");
  releaseNamedMutex(acq.handle, makeFfi(WAIT_OBJECT_0));
  assert.equal(released, 1);
  assert.equal(closed, 1);

  const busy = acquireNamedMutex("Local\\Test", makeFfi(WAIT_TIMEOUT));
  assert.equal(busy.outcome, "busy");
  assert.equal(busy.handle, null);
  assert.equal(closed, 2);

  const abandoned = acquireNamedMutex("Local\\Test", makeFfi(WAIT_ABANDONED));
  assert.equal(abandoned.outcome, "abandoned");
  assert.equal(abandoned.handle, fakeHandle);
  releaseNamedMutex(abandoned.handle, makeFfi(WAIT_ABANDONED));
  assert.equal(released, 2);
  assert.equal(closed, 3);

  const failed = acquireNamedMutex("Local\\Test", makeFfi(WAIT_FAILED));
  assert.equal(failed.outcome, "failed");
  assert.equal(failed.handle, null);
  assert.equal(closed, 4);
});

test("validateOpenWebRequest enforces UUIDs, session match, expiry, future skew, dedupe, and hard cap", () => {
  const { validateOpenWebRequest, MAX_PROCESSED_REQUEST_IDS } = require("./dsh_auth_monitor.cjs");
  const crypto = require("node:crypto");
  const sessionId = crypto.randomUUID();
  const otherSession = crypto.randomUUID();
  const reqId = crypto.randomUUID();
  const now = Date.now();
  const processed = new Set();

  const makePayload = (overrides = {}) => JSON.stringify({
    request_id: reqId,
    monitor_session_id: sessionId,
    created_at: new Date(now - 1000).toISOString(),
    expires_at: new Date(now + 20_000).toISOString(),
    ...overrides,
  });

  assert.equal(validateOpenWebRequest(makePayload(), sessionId, processed, now).ok, true);
  assert.equal(validateOpenWebRequest(makePayload({ monitor_session_id: otherSession }), sessionId, processed, now).reason, "session_mismatch");
  assert.equal(validateOpenWebRequest(makePayload({ expires_at: new Date(now - 1).toISOString() }), sessionId, processed, now).reason, "expired");
  assert.equal(validateOpenWebRequest(makePayload({ created_at: new Date(now + 60_000).toISOString() }), sessionId, processed, now).reason, "future_created_at");
  assert.equal(validateOpenWebRequest(makePayload({ request_id: "not-a-uuid" }), sessionId, processed, now).reason, "invalid_uuid");
  assert.equal(validateOpenWebRequest(JSON.stringify({ extra: 1 }), sessionId, processed, now).reason, "unexpected_fields");

  processed.add(reqId);
  assert.equal(validateOpenWebRequest(makePayload(), sessionId, processed, now).reason, "duplicate_request_id");

  const fullSet = new Set();
  for (let i = 0; i < MAX_PROCESSED_REQUEST_IDS; i += 1) fullSet.add(`id-${i}`);
  assert.equal(
    validateOpenWebRequest(makePayload({ request_id: crypto.randomUUID() }), sessionId, fullSet, now).reason,
    "processed_id_limit_reached"
  );
});

test("processOpenWebTrigger consumes trigger, transitions pending -> result, preserves secret non-exposure, and blocks replay", () => {
  const fs = require("node:fs");
  const os = require("node:os");
  const path = require("node:path");
  const crypto = require("node:crypto");
  const { processOpenWebTrigger, writeStatus, cleanupStaleOpenWebFiles } = require("./dsh_auth_monitor.cjs");

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dsh-open-web-test-"));
  try {
    const statusPath = path.join(dir, "dsh_auth_status.json");
    const triggerPath = `${statusPath}.open-web`;
    const sessionId = crypto.randomUUID();
    const reqId = crypto.randomUUID();
    const secretToken = "SecretLaunchToken1234567890ABCD";
    const launch = {
      origin: "http://127.0.0.1:3080",
      host: "127.0.0.1:3080",
      token: secretToken,
      url: `http://127.0.0.1:3080/?token=${secretToken}`,
    };

    const now = Date.now();
    fs.writeFileSync(triggerPath, JSON.stringify({
      request_id: reqId,
      monitor_session_id: sessionId,
      created_at: new Date(now - 500).toISOString(),
      expires_at: new Date(now + 20_000).toISOString(),
    }));

    const processed = new Set();
    const snapshots = [];
    let openedUrl = null;
    let mutexReleases = 0;
    const { createWin32Ffi } = require("./dsh_auth_monitor.cjs");
    const realFfi = process.platform === "win32"
      ? createWin32Ffi(path.resolve(__dirname, "..", "..", "node_modules", "koffi"))
      : null;
    const mockMutexFfi = {
      ...(realFfi || {}),
      CreateMutexW: () => ({ id: "req-mutex" }),
      WaitForSingleObject: () => 0,
      ReleaseMutex: () => { mutexReleases += 1; return true; },
      CloseHandle: () => true,
    };

    // Fail-closed when FFI is unavailable: trigger must NOT be consumed and openUrl must NOT be called
    const noFfiOutcome = processOpenWebTrigger({
      statusPath,
      monitorSessionId: sessionId,
      processedRequestIds: processed,
      getLaunch: () => launch,
      isRunning: () => true,
      ffi: null,
      openUrl: () => { throw new Error("must not open when FFI is unavailable"); },
      onStateChange: () => { throw new Error("must not mutate state when FFI is unavailable"); },
      nowMs: () => now,
    });
    assert.equal(noFfiOutcome.handled, false);
    assert.equal(noFfiOutcome.reason, "ffi_unavailable");
    assert.equal(fs.existsSync(triggerPath), true);

    const outcome = processOpenWebTrigger({
      statusPath,
      monitorSessionId: sessionId,
      processedRequestIds: processed,
      getLaunch: () => launch,
      isRunning: () => true,
      ffi: mockMutexFfi,
      openUrl: (url) => {
        openedUrl = url;
        return { status: "os_accepted", error_code: null };
      },
      onStateChange: (patch) => {
        snapshots.push(patch);
        writeStatus(statusPath, {
          api_key_status: "configured",
          account_status: "credential_stored",
          web_status: "running",
          monitor_session_id: sessionId,
          open_web_pending: patch.open_web_pending ?? null,
          open_web_result: patch.open_web_result ?? null,
        });
      },
      nowMs: () => now,
    });

    assert.equal(outcome.handled, true);
    assert.equal(outcome.status, "os_accepted");
    assert.equal(openedUrl, launch.url);
    assert.equal(mutexReleases, 1);
    assert.equal(fs.existsSync(triggerPath), false);
    assert.equal(snapshots.length, 2);
    assert.equal(snapshots[0].open_web_pending.request_id, reqId);
    assert.equal(snapshots[0].open_web_result, null);
    assert.equal(snapshots[1].open_web_pending, null);
    assert.equal(snapshots[1].open_web_result.status, "os_accepted");

    // Verify status JSON contains NO secret token or URL
    const persisted = fs.readFileSync(statusPath, "utf8");
    assert.doesNotMatch(persisted, new RegExp(secretToken, "u"));
    assert.doesNotMatch(persisted, /127\.0\.0\.1:3080/u);

    // Verify replay of same request_id is rejected
    fs.writeFileSync(triggerPath, JSON.stringify({
      request_id: reqId,
      monitor_session_id: sessionId,
      created_at: new Date(now - 500).toISOString(),
      expires_at: new Date(now + 20_000).toISOString(),
    }));
    const replay = processOpenWebTrigger({
      statusPath,
      monitorSessionId: sessionId,
      processedRequestIds: processed,
      getLaunch: () => launch,
      isRunning: () => true,
      ffi: mockMutexFfi,
      openUrl: () => { throw new Error("must not open on replay"); },
      onStateChange: () => {},
      nowMs: () => now,
    });
    assert.equal(replay.handled, false);
    assert.equal(replay.reason, "duplicate_request_id");
    assert.equal(mutexReleases, 2);

    // Verify startup stale cleanup removes leftover trigger
    fs.writeFileSync(triggerPath, "{}");
    assert.equal(cleanupStaleOpenWebFiles(statusPath), true);
    assert.equal(fs.existsSync(triggerPath), false);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("real Koffi win32-x64 module loads from gui/node_modules and binds ShellExecuteExW ABI", { skip: process.platform !== "win32" }, () => {
  const path = require("node:path");
  const crypto = require("node:crypto");
  const {
    createWin32Ffi,
    acquireNamedMutex,
    releaseNamedMutex,
    EXPECTED_SHELLEXECUTEINFOW_X64_SIZE,
  } = require("./dsh_auth_monitor.cjs");

  const koffiPath = path.resolve(__dirname, "..", "..", "node_modules", "koffi");
  const ffi = createWin32Ffi(koffiPath);
  assert.ok(ffi, "Expected Koffi Win32 FFI to load from gui/node_modules/koffi");
  assert.equal(ffi.structSize, EXPECTED_SHELLEXECUTEINFOW_X64_SIZE);

  const mutexName = `Local\\Poverello.Dsh.UnitTest.${crypto.randomUUID()}`;
  const first = acquireNamedMutex(mutexName, ffi);
  assert.equal(first.outcome, "acquired");
  try {
    // Re-acquiring from the same thread succeeds in Win32 mutexes; verify handle release works cleanly
    assert.ok(first.handle);
  } finally {
    releaseNamedMutex(first.handle, ffi);
  }
});

test("monitor fails closed on Windows when Koffi FFI is unavailable and does not overwrite existing status", { skip: process.platform !== "win32" }, () => {
  const fs = require("node:fs");
  const os = require("node:os");
  const path = require("node:path");
  const { spawnSync } = require("node:child_process");

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dsh-monitor-failclosed-"));
  try {
    const fakeEntry = path.join(dir, "fake-dsh.js");
    const statusPath = path.join(dir, "dsh_auth_status.json");
    const sentinel = JSON.stringify({ sentinel: "must-not-be-overwritten" });
    fs.writeFileSync(fakeEntry, "console.log('should never run');\n");
    fs.writeFileSync(statusPath, sentinel);

    const monitorScript = path.resolve(__dirname, "dsh_auth_monitor.cjs");
    const res = spawnSync(
      process.execPath,
      [monitorScript, fakeEntry, statusPath, path.join(dir, "missing-koffi")],
      { encoding: "utf8", timeout: 5000 }
    );
    assert.equal(res.status, 1);
    assert.equal(fs.readFileSync(statusPath, "utf8"), sentinel);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("readRegularFileNoFollowWindows rejects all error paths and always closes valid handles", () => {
  const { readRegularFileNoFollowWindows } = require("./dsh_auth_monitor.cjs");

  // 1. Invalid handle (-1) -> CloseFileHandle must NOT be called
  let closed = 0;
  const invalidFfi = {
    CreateFileW: () => -1,
    GetFileType: () => 1,
    GetFileInformationByHandleEx: () => true,
    GetFileSizeEx: () => true,
    ReadFile: () => true,
    CloseFileHandle: () => { closed += 1; return true; },
  };
  assert.deepEqual(readRegularFileNoFollowWindows("C:\\fake.json", invalidFfi), { ok: false, reason: "invalid_handle" });
  assert.equal(closed, 0);

  const makeValidFfi = (overrides = {}) => {
    let closeCount = 0;
    const ffi = {
      fileAttributeTagInfoSize: 8,
      CreateFileW: () => 42,
      GetFileType: () => 1,
      GetFileInformationByHandleEx: (_h, _cls, out) => { out.FileAttributes = 32; out.ReparseTag = 0; return true; },
      GetFileSizeEx: (_h, out) => { out[0] = 5; return true; },
      ReadFile: (_h, buf, len, readOut) => { Buffer.from("hello").copy(buf); readOut[0] = len; return true; },
      CloseFileHandle: () => { closeCount += 1; return true; },
      ...overrides,
    };
    return { ffi, getClosed: () => closeCount };
  };

  // 2. Attribute query failure
  {
    const { ffi, getClosed } = makeValidFfi({ GetFileInformationByHandleEx: () => false });
    assert.deepEqual(readRegularFileNoFollowWindows("C:\\fake.json", ffi), { ok: false, reason: "attribute_query_failed" });
    assert.equal(getClosed(), 1);
  }

  // 3. Directory attribute
  {
    const { ffi, getClosed } = makeValidFfi({
      GetFileInformationByHandleEx: (_h, _cls, out) => { out.FileAttributes = 0x10; out.ReparseTag = 0; return true; },
    });
    assert.deepEqual(readRegularFileNoFollowWindows("C:\\fake.json", ffi), { ok: false, reason: "directory" });
    assert.equal(getClosed(), 1);
  }

  // 4. Reparse point attribute
  {
    const { ffi, getClosed } = makeValidFfi({
      GetFileInformationByHandleEx: (_h, _cls, out) => { out.FileAttributes = 0x0420; out.ReparseTag = 0xa000000c; return true; },
    });
    assert.deepEqual(readRegularFileNoFollowWindows("C:\\fake.json", ffi), { ok: false, reason: "reparse_point" });
    assert.equal(getClosed(), 1);
  }

  // 5. Size 0
  {
    const { ffi, getClosed } = makeValidFfi({ GetFileSizeEx: (_h, out) => { out[0] = 0; return true; } });
    assert.deepEqual(readRegularFileNoFollowWindows("C:\\fake.json", ffi), { ok: false, reason: "invalid_file_size" });
    assert.equal(getClosed(), 1);
  }

  // 6. Size exceeds maxBytes
  {
    const { ffi, getClosed } = makeValidFfi({ GetFileSizeEx: (_h, out) => { out[0] = 8192; return true; } });
    assert.deepEqual(readRegularFileNoFollowWindows("C:\\fake.json", ffi, 4096), { ok: false, reason: "invalid_file_size" });
    assert.equal(getClosed(), 1);
  }

  // 7. Short read
  {
    const { ffi, getClosed } = makeValidFfi({
      ReadFile: (_h, _buf, _len, readOut) => { readOut[0] = 2; return true; },
    });
    assert.deepEqual(readRegularFileNoFollowWindows("C:\\fake.json", ffi), { ok: false, reason: "short_read" });
    assert.equal(getClosed(), 1);
  }

  // 8. ReadFile failure
  {
    const { ffi, getClosed } = makeValidFfi({ ReadFile: () => false });
    assert.deepEqual(readRegularFileNoFollowWindows("C:\\fake.json", ffi), { ok: false, reason: "read_failed" });
    assert.equal(getClosed(), 1);
  }
});

test("Windows no-follow CreateFileW reads normal file, rejects real junction reparse point, and blocks rename-to-open swap", { skip: process.platform !== "win32" }, () => {
  const fs = require("node:fs");
  const os = require("node:os");
  const path = require("node:path");
  const crypto = require("node:crypto");
  const { spawnSync } = require("node:child_process");
  const {
    createWin32Ffi,
    readRegularFileNoFollowWindows,
    processOpenWebTrigger,
  } = require("./dsh_auth_monitor.cjs");

  const koffiPath = path.resolve(__dirname, "..", "..", "node_modules", "koffi");
  const ffi = createWin32Ffi(koffiPath);
  assert.ok(ffi, "Expected real Koffi Win32 FFI");

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dsh-nofollow-real-"));
  const junctionPaths = [];
  try {
    // 1. Normal temp file read via same HANDLE
    const normalFile = path.join(dir, "normal.json");
    fs.writeFileSync(normalFile, '{"hello":"win32"}');
    const okRead = readRegularFileNoFollowWindows(normalFile, ffi);
    assert.deepEqual(okRead, { ok: true, text: '{"hello":"win32"}' });

    // 2. Real Win32 Junction (reparse point) rejected by attribute check without reading target
    const targetDir = path.join(dir, "target-dir");
    const junction = path.join(dir, "reparse-junction");
    fs.mkdirSync(targetDir);
    const mk = spawnSync("cmd.exe", ["/c", "mklink", "/J", junction, targetDir], { encoding: "utf8" });
    assert.equal(mk.status, 0, `mklink /J failed: ${mk.stderr}`);
    junctionPaths.push(junction);
    const jRead = readRegularFileNoFollowWindows(junction, ffi);
    assert.deepEqual(jRead, { ok: false, reason: "reparse_point" });

    // 3. Deterministic swap between rename and CreateFileW in processOpenWebTrigger
    const statusPath = path.join(dir, "dsh_auth_status.json");
    const triggerPath = `${statusPath}.open-web`;
    const sessionId = crypto.randomUUID();
    const reqId = crypto.randomUUID();
    const now = Date.now();
    fs.writeFileSync(triggerPath, JSON.stringify({
      request_id: reqId,
      monitor_session_id: sessionId,
      created_at: new Date(now - 500).toISOString(),
      expires_at: new Date(now + 20_000).toISOString(),
    }));

    let browserCalled = false;
    const swapResult = processOpenWebTrigger({
      statusPath,
      monitorSessionId: sessionId,
      processedRequestIds: new Set(),
      getLaunch: () => ({ url: "http://127.0.0.1:3080/?token=abcdefghijklmnopqrstuvwx" }),
      isRunning: () => true,
      ffi,
      openUrl: () => { browserCalled = true; return { status: "os_accepted", error_code: null }; },
      onStateChange: () => { throw new Error("must not mutate state on swapped reparse point"); },
      nowMs: () => now,
      beforeOpen: (processingPath) => {
        fs.unlinkSync(processingPath);
        const mkSwap = spawnSync("cmd.exe", ["/c", "mklink", "/J", processingPath, targetDir], { encoding: "utf8" });
        assert.equal(mkSwap.status, 0, `swap mklink /J failed: ${mkSwap.stderr}`);
        junctionPaths.push(processingPath);
      },
    });
    assert.equal(swapResult.handled, false);
    assert.equal(swapResult.reason, "reparse_point");
    assert.equal(browserCalled, false);
  } finally {
    for (const jp of junctionPaths) {
      spawnSync("cmd.exe", ["/c", "rmdir", jp]);
    }
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
