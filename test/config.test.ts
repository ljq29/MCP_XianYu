import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { CONFIG_TEMPLATE, loadConfig, parseListenAddress, resolveAppConfig } from "../src/config.js";

function tempConfig(): { dir: string; path: string } {
  const dir = mkdtempSync(join(tmpdir(), "xianyu-config-"));
  return { dir, path: join(dir, "config.yaml") };
}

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

test("resolveAppConfig creates the template and writes back a generated token", () => {
  const { dir, path } = tempConfig();
  try {
    const resolved = resolveAppConfig({
      XIANYU_MCP_CONFIG: path,
      EGO_MCP_TOKEN: "ego-token",
    });

    assert.equal(resolved.configPath, path);
    assert.equal(resolved.configCreated, true);
    assert.equal(resolved.tokenGenerated, true);
    assert.match(resolved.config.xianyuToken, /^xy_[A-Za-z0-9_-]{20,}$/);
    assert.equal(resolved.config.xianyuListen, "0.0.0.0:8788");
    assert.equal(resolved.config.xianyuInboxPath, join(dir, "data", "xianyu-inbox.json"));

    const written = readFileSync(path, "utf8");
    assert.match(written, /# xianyu-mcp configuration/);
    assert.match(written, /PLAINTEXT/);
    assert.ok(written.includes(`token: "${resolved.config.xianyuToken}"`));

    const second = resolveAppConfig({
      XIANYU_MCP_CONFIG: path,
      EGO_MCP_TOKEN: "ego-token",
    });
    assert.equal(second.configCreated, false);
    assert.equal(second.tokenGenerated, false);
    assert.equal(second.config.xianyuToken, resolved.config.xianyuToken);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("resolveAppConfig keeps comments when writing back into an edited config", () => {
  const { dir, path } = tempConfig();
  try {
    const custom = CONFIG_TEMPLATE.replace(
      "# Background watch interval in milliseconds (integer >= 10000).\nwatch_interval_ms: 30000",
      "# my custom note\nwatch_interval_ms: 45000",
    );
    assert.ok(custom.includes("# my custom note"));
    writeFileSync(path, custom, "utf8");

    const resolved = resolveAppConfig({
      XIANYU_MCP_CONFIG: path,
      EGO_MCP_TOKEN: "ego-token",
    });

    assert.equal(resolved.config.xianyuWatchIntervalMs, 45_000);
    const written = readFileSync(path, "utf8");
    assert.ok(written.includes("# my custom note"));
    assert.ok(written.includes("watch_interval_ms: 45000"));
    assert.ok(written.includes(resolved.config.xianyuToken));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("environment variables override config.yaml values", () => {
  const { dir, path } = tempConfig();
  try {
    writeFileSync(
      path,
      [
        'listen: "127.0.0.1:9000"',
        'token: "file-token"',
        'ego_mcp_url: "http://127.0.0.1:9999/mcp"',
        'ego_mcp_token: "file-ego-token"',
        'inbox_path: "custom/inbox.json"',
        "watch_interval_ms: 20000",
      ].join("\n"),
      "utf8",
    );

    const fromFile = resolveAppConfig({ XIANYU_MCP_CONFIG: path });
    assert.equal(fromFile.config.xianyuListen, "127.0.0.1:9000");
    assert.equal(fromFile.config.xianyuToken, "file-token");
    assert.equal(fromFile.config.egoMcpUrl, "http://127.0.0.1:9999/mcp");
    assert.equal(fromFile.config.egoMcpToken, "file-ego-token");
    assert.equal(fromFile.config.xianyuInboxPath, join(dir, "custom", "inbox.json"));
    assert.equal(fromFile.config.xianyuWatchIntervalMs, 20_000);

    const fromEnv = resolveAppConfig({
      XIANYU_MCP_CONFIG: path,
      XIANYU_MCP_LISTEN: "127.0.0.1:9100",
      XIANYU_MCP_TOKEN: "env-token",
      EGO_MCP_TOKEN: "env-ego-token",
      XIANYU_WATCH_INTERVAL_MS: "15000",
    });
    assert.equal(fromEnv.config.xianyuListen, "127.0.0.1:9100");
    assert.equal(fromEnv.config.xianyuToken, "env-token");
    assert.equal(fromEnv.config.egoMcpToken, "env-ego-token");
    assert.equal(fromEnv.config.xianyuWatchIntervalMs, 15_000);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("rotateToken replaces the stored token and ignores XIANYU_MCP_TOKEN for that run", () => {
  const { dir, path } = tempConfig();
  try {
    const first = resolveAppConfig({ XIANYU_MCP_CONFIG: path, EGO_MCP_TOKEN: "ego-token" });
    const rotated = resolveAppConfig(
      { XIANYU_MCP_CONFIG: path, EGO_MCP_TOKEN: "ego-token", XIANYU_MCP_TOKEN: "env-token" },
      { rotateToken: true },
    );
    assert.equal(rotated.tokenGenerated, true);
    assert.notEqual(rotated.config.xianyuToken, first.config.xianyuToken);
    assert.ok(rotated.config.xianyuToken.startsWith("xy_"));
    assert.ok(readFileSync(path, "utf8").includes(rotated.config.xianyuToken));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("resolveAppConfig rejects invalid config.yaml values", () => {
  const { dir, path } = tempConfig();
  try {
    writeFileSync(path, "watch_interval_ms: 5000\n", "utf8");
    assert.throws(
      () => resolveAppConfig({ XIANYU_MCP_CONFIG: path, EGO_MCP_TOKEN: "ego-token" }),
      /watch_interval_ms/,
    );

    writeFileSync(path, "listen: 123\n", "utf8");
    assert.throws(
      () => resolveAppConfig({ XIANYU_MCP_CONFIG: path, EGO_MCP_TOKEN: "ego-token" }),
      /listen/,
    );

    writeFileSync(path, "- one\n- two\n", "utf8");
    assert.throws(
      () => resolveAppConfig({ XIANYU_MCP_CONFIG: path, EGO_MCP_TOKEN: "ego-token" }),
      /YAML mapping/,
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
