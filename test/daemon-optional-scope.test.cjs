"use strict";

const assert = require("node:assert/strict");
const { test } = require("node:test");
const { setImmediate } = require("node:timers/promises");

const address = { protocol: 2, host: "127.0.0.1", port: 42123, token: "ab".repeat(32) };

test("optional mail reads work on a fully accessible account among several exposed ones", async () => {
  const globals = { WebSocket: global.WebSocket, browser: global.browser, crypto: global.crypto };
  const sockets = [];
  class Socket {
    static OPEN = 1;
    readyState = 1;
    bufferedAmount = 0;
    frames = [];
    constructor() { sockets.push(this); }
    send(frame) { this.frames.push(JSON.parse(frame)); }
    incoming(frame) { this.onmessage({ data: JSON.stringify(frame) }); }
    close() { this.onclose({ code: 1012 }); }
  }
  const account = id => ({
    id, identities: [{ id: `identity-${id}`, email: `${id}@example.invalid` }],
    rootFolder: { id: `${id}://`, accountId: id, isRoot: true, subFolders: [
      { id: `${id}://Inbox`, accountId: id, path: "/Inbox", specialUse: ["inbox"] },
    ] },
  });
  const work = account("work");
  const personal = account("personal");
  const calls = [];
  const listeners = { addListener() {} };
  const modules = ["experiment.gloda", "experiment.attachments", "experiment.folder-sync", "experiment.advanced-mail",
    "experiment.calendar"];
  if (!globals.crypto) global.crypto = require("node:crypto").webcrypto;
  Object.assign(global, {
    WebSocket: Socket,
    browser: {
      runtime: { getBrowserInfo: async () => ({ version: "154.0" }), getManifest: () => ({ version: "0.10.0" }), onMessage: listeners },
      storage: { local: { get: async () => ({ daemonConnection: address,
        daemonSettings: { allowedAccounts: ["work", "personal"], modules } }) }, onChanged: listeners },
      accounts: { list: async () => [work, personal], getDefault: async () => work,
        getDefaultIdentity: async id => (id === "work" ? work : personal).identities[0] },
      folders: {},
      mcpServer: {
        configureDaemon: async () => ({ success: true, modules }),
        callDaemonTool: async (op, args) => { calls.push([op, args]); return { success: true }; },
        cancelDaemonTool: async () => {},
      },
    },
  });
  try {
    await import("../extension/daemon-background.mjs");
    await setImmediate();
    const [socket] = sockets;
    socket.onopen();
    socket.incoming({ type: "welcome", protocol: 2 });
    let nextId = 0;
    async function request(op, params, scope = { accounts: ["work"], headers: [] }) {
      const id = String(++nextId);
      socket.incoming({ type: "request", id, op, params: { ...params, _scope: scope } });
      await setImmediate();
      const response = socket.frames.find(frame => frame.id === id);
      assert.ok(response, `missing response for ${op}`);
      return response;
    }
    const inbox = "work://Inbox";
    const other = "personal://Inbox";
    const ref = { messageId: "message", folderPath: inbox };
    const compose = { from: "identity-work", to: "a@example.invalid", subject: "s", body: "b" };
    const allowed = [
      ["refreshFolder", { folderPath: inbox }],
      ["searchAttachments", { folderPath: inbox, nameContains: "a" }],
      ["searchMessages", { query: "a", searchBody: true, folderPath: inbox }],
      ["getMessage", { ...ref, saveAttachments: true }],
      ["getMessages", { messages: [ref], saveAttachments: true }],
      ["dryRunCompose", compose, { _identityAccount: "work", _sentFolder: "work://Inbox" }],
    ];
    for (const [op, params, internal] of allowed) {
      const response = await request(op, { ...params, ...internal });
      assert.equal(response.ok, true, `${op}: ${JSON.stringify(response.error)}`);
      // The Experiment itself separates daemon routing data from tool parameters.
      assert.deepEqual(calls.at(-1), [op, { ...params, ...internal, _scope: { accounts: ["work"], headers: [] } }]);
    }
    calls.length = 0;
    const denied = [
      // These would reach every exposed account, not only the ones in scope.
      ["searchAttachments", { nameContains: "a" }],
      ["searchMessages", { query: "a", searchBody: true }],
      // Resources outside the scope.
      ["refreshFolder", { folderPath: other }],
      ["searchAttachments", { folderPath: other, nameContains: "a" }],
      ["getMessages", { messages: [ref, { messageId: "message", folderPath: other }], saveAttachments: true }],
      ["dryRunCompose", { ...compose, from: "identity-personal" }],
    ];
    for (const [op, params] of denied) {
      assert.equal((await request(op, params)).error?.code, "access_denied", `${op} ${JSON.stringify(params)}`);
    }
    for (const [op, params] of allowed) {
      const response = await request(op, params, { accounts: ["work"], headers: ["work"] });
      assert.equal(response.error?.code, "access_denied", `${op} on a header-only account`);
    }
    assert.deepEqual(calls, []);
    // The Experiment checks stored attendees against the identity the daemon authorized.
    const event = { eventId: "event", calendarId: "calendar", _inviteIdentity: "identity-work" };
    assert.equal((await request("updateEvent", event, { accounts: [], headers: [] })).ok, true);
    assert.equal(calls.pop()[1]._inviteIdentity, "identity-work");
    const everything = { accounts: ["work", "personal"], headers: [] };
    assert.equal((await request("searchAttachments", { nameContains: "a" }, everything)).ok, true);
  } finally {
    for (const socket of sockets) socket.close();
    Object.assign(global, { WebSocket: globals.WebSocket, browser: globals.browser });
    if (!globals.crypto) delete global.crypto;
  }
});
