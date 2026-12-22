import assert from "node:assert/strict";
import test from "node:test";
import { loadConfig, parseListenAddress } from "../src/config.js";

test("loadConfig applies local HTTP defaults", () => {
  const config = loadConfig({
    XIANYU_MCP_TOKEN: "server-token",
    EGO_MCP_TOKEN: "ego-token",
  });

  assert.deepEqual(config, {
    xianyuListen: "0.0.0.0:8788",
    xianyuToken: "server-token",
    egoMcpUrl: "http://127.0.0.1:8787/mcp",
    egoMcpToken: "ego-token",
    xianyuInboxPath: "data/xianyu-inbox.json",
    xianyuWatchIntervalMs: 30_000,
  });
});

test("loadConfig reads inbox path and watch interval overrides", () => {
  const config = loadConfig({
    XIANYU_MCP_TOKEN: "server-token",
    EGO_MCP_TOKEN: "ego-token",
    XIANYU_INBOX_PATH: " custom/inbox.json ",
    XIANYU_WATCH_INTERVAL_MS: "15000",
  });

  assert.equal(config.xianyuInboxPath, "custom/inbox.json");
  assert.equal(config.xianyuWatchIntervalMs, 15_000);
});

test("loadConfig still allows an explicit listen address", () => {
  const config = loadConfig({
    XIANYU_MCP_TOKEN: "server-token",
    EGO_MCP_TOKEN: "ego-token",
    XIANYU_MCP_LISTEN: "0.0.0.0:9000",
  });

  assert.equal(config.xianyuListen, "0.0.0.0:9000");
});

test("loadConfig rejects an invalid watch interval", () => {
  const base = { XIANYU_MCP_TOKEN: "server-token", EGO_MCP_TOKEN: "ego-token" };
  assert.throws(() => loadConfig({ ...base, XIANYU_WATCH_INTERVAL_MS: "5000" }), /XIANYU_WATCH_INTERVAL_MS/);
  assert.throws(() => loadConfig({ ...base, XIANYU_WATCH_INTERVAL_MS: "abc" }), /XIANYU_WATCH_INTERVAL_MS/);
});

test("loadConfig requires both tokens", () => {
  assert.throws(() => loadConfig({ EGO_MCP_TOKEN: "ego-token" }), /XIANYU_MCP_TOKEN/);
  assert.throws(() => loadConfig({ XIANYU_MCP_TOKEN: "server-token" }), /EGO_MCP_TOKEN/);
});

test("parseListenAddress validates host and port", () => {
  assert.deepEqual(parseListenAddress("0.0.0.0:9000"), { host: "0.0.0.0", port: 9000 });
  assert.throws(() => parseListenAddress("127.0.0.1"), /Invalid/);
  assert.throws(() => parseListenAddress("127.0.0.1:0"), /Invalid/);
  assert.throws(() => parseListenAddress("127.0.0.1:65536"), /Invalid/);
});
