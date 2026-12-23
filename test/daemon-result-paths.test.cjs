"use strict";

const { it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const source = fs.readFileSync(path.resolve(__dirname, "../extension/mcp_server/api.js"), "utf8");
const start = source.indexOf("function convertResult(");
const end = source.indexOf("daemonDispatcher = async", start);
assert.ok(start >= 0 && end > start, "Production convertResult must exist");

it("converts duplicate locations to folder ids, which the daemon can resolve", () => {
  const runtime = vm.createContext({
    MailServices: { folderLookup: { getFolderForURL: uri => ({ uri }) } },
    isFolderAccessible: () => true,
    context: { extension: { folderManager: { convert: folder => ({ id: `id:${folder.uri}` }) } } },
  });
  vm.runInContext(source.slice(start, end), runtime);
  const result = runtime.convertResult([{ folderPath: "a", subject: "a", dupLocations: ["b", "c"] }]);
  assert.deepEqual(JSON.parse(JSON.stringify(result)),
    [{ folderPath: "id:a", subject: "a", dupLocations: ["id:b", "id:c"] }]);
});
