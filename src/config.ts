import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, isAbsolute, resolve } from "node:path";
import { isSea } from "node:sea";
import { isMap, parse as parseYaml, parseDocument } from "yaml";

export interface AppConfig {
  xianyuListen: string;
  xianyuToken: string;
  egoMcpUrl: string;
  egoMcpToken: string;
  xianyuInboxPath: string;
  xianyuWatchIntervalMs: number;
}

export interface ListenAddress {
  host: string;
  port: number;
}

export const CONFIG_FILE_NAME = "config.yaml";

export const CONFIG_TEMPLATE = `# xianyu-mcp configuration
#
# This file is created next to xianyu-mcp.exe on first run. Values here are
# used by the HTTP MCP server. Environment variables override these values;
# built-in defaults apply when a key is missing or empty.

# Address to listen on.
# Default: "0.0.0.0:8788" (all IPv4 interfaces).
# Use "127.0.0.1:8788" to keep the listener on loopback only.
# WARNING: binding 0.0.0.0 exposes the server to every interface that can route
# here, and anyone holding the bearer token can search Xianyu and message
# sellers on this account. Restrict access with a firewall or loopback binding.
listen: "0.0.0.0:8788"

# Bearer token clients must send as "Authorization: Bearer <token>".
# Empty: a token is generated on startup and written back into this file with
# all comments preserved, then reused on later restarts. XIANYU_MCP_TOKEN
# overrides it. WARNING: this token is stored here in PLAINTEXT. Keep the
# folder private, and pass --rotate-token (or delete the value) if it leaks.
token: ""

# ego-bridge MCP endpoint that drives the browser (required).
ego_mcp_url: "http://127.0.0.1:8787/mcp"

# ego-bridge execute token, printed by start-ego-bridge.bat (required).
ego_mcp_token: ""

# Local inbox file for watched conversations. Relative paths resolve against
# the directory containing this config.yaml.
inbox_path: "data/xianyu-inbox.json"

# Background watch interval in milliseconds (integer >= 10000).
watch_interval_ms: 30000
`;

export interface FileConfig {
  listen?: string;
  token?: string;
  egoMcpUrl?: string;
  egoMcpToken?: string;
  inboxPath?: string;
  watchIntervalMs?: number;
}

export interface LoadConfigOptions {
  /** Directory used to resolve relative inbox paths from config.yaml. */
  baseDir?: string;
  /** Config file path shown in error messages. */
  configPath?: string;
}

export interface ResolvedAppConfig {
  config: AppConfig;
  configPath: string;
  configCreated: boolean;
  tokenGenerated: boolean;
}

export function parseListenAddress(value: string): ListenAddress {
  const match = /^(.*):(\d+)$/.exec(value);
  if (!match) {
    throw new Error(`Invalid XIANYU_MCP_LISTEN value: ${value}`);
  }

  const host = match[1];
  const port = Number(match[2]);
  if (!host || !Number.isInteger(port) || port < 1 || port > 65535) {
    throw new Error(`Invalid XIANYU_MCP_LISTEN value: ${value}`);
  }

  return { host, port };
}

function firstNonEmpty(...values: Array<string | undefined>): string | undefined {
  for (const value of values) {
    const trimmed = value?.trim();
    if (trimmed) {
      return trimmed;
    }
  }
  return undefined;
}

function fileString(value: unknown, key: string, configPath: string): string | undefined {
  if (value === undefined || value === null) {
    return undefined;
  }
  if (typeof value !== "string") {
    throw new Error(`Invalid ${key} in ${configPath}: expected a string`);
  }
  const trimmed = value.trim();
  return trimmed || undefined;
}

function parseFileConfig(text: string, configPath: string): FileConfig {
  let raw: unknown;
  try {
    raw = parseYaml(text);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    throw new Error(`Failed to parse ${configPath}: ${message}`);
  }
  if (raw === null || raw === undefined) {
    return {};
  }
  if (typeof raw !== "object" || Array.isArray(raw)) {
    throw new Error(`Invalid ${configPath}: expected a YAML mapping`);
  }
  const record = raw as Record<string, unknown>;
  const watchInterval = record.watch_interval_ms;
  if (
    watchInterval !== undefined &&
    watchInterval !== null &&
    (typeof watchInterval !== "number" || !Number.isInteger(watchInterval) || watchInterval < 10_000)
  ) {
    throw new Error(`Invalid watch_interval_ms in ${configPath}: must be an integer >= 10000`);
  }
  return {
    listen: fileString(record.listen, "listen", configPath),
    token: fileString(record.token, "token", configPath),
    egoMcpUrl: fileString(record.ego_mcp_url, "ego_mcp_url", configPath),
    egoMcpToken: fileString(record.ego_mcp_token, "ego_mcp_token", configPath),
    inboxPath: fileString(record.inbox_path, "inbox_path", configPath),
    watchIntervalMs: typeof watchInterval === "number" ? watchInterval : undefined,
  };
}

/** Default config file location: config.yaml next to the exe, or in the cwd when run with node. */
export function defaultConfigPath(env: NodeJS.ProcessEnv = process.env): string {
  const override = env.XIANYU_MCP_CONFIG?.trim();
  if (override) {
    return resolve(override);
  }
  if (isSea()) {
    return resolve(dirname(process.execPath), CONFIG_FILE_NAME);
  }
  return resolve(process.cwd(), CONFIG_FILE_NAME);
}

export function generateToken(): string {
  return `xy_${randomBytes(24).toString("base64url")}`;
}

function writeTokenToConfig(configPath: string, currentText: string, token: string): void {
  let document = parseDocument(currentText);
  if (document.errors.length > 0 || !isMap(document.contents)) {
    document = parseDocument(CONFIG_TEMPLATE);
  }
  document.set("token", token);
  writeFileSync(configPath, document.toString(), { mode: 0o600 });
}

interface LoadedConfigFile {
  text: string;
  fileConfig: FileConfig;
  created: boolean;
}

function loadOrCreateConfigFile(configPath: string): LoadedConfigFile {
  let text: string;
  let created = false;
  if (!existsSync(configPath)) {
    mkdirSync(dirname(configPath), { recursive: true });
    text = CONFIG_TEMPLATE;
    writeFileSync(configPath, text, { mode: 0o600 });
    created = true;
  } else {
    text = readFileSync(configPath, "utf8");
  }
  const fileConfig = text.trim() ? parseFileConfig(text, configPath) : {};
  return { text, fileConfig, created };
}

export function loadConfig(
  env: NodeJS.ProcessEnv = process.env,
  file: FileConfig = {},
  options: LoadConfigOptions = {},
): AppConfig {
  const configHint = options.configPath ? ` (edit ${options.configPath})` : "";

  const xianyuListen = firstNonEmpty(env.XIANYU_MCP_LISTEN, file.listen) ?? "0.0.0.0:8788";
  parseListenAddress(xianyuListen);

  const xianyuToken = firstNonEmpty(env.XIANYU_MCP_TOKEN, file.token);
  if (!xianyuToken) {
    throw new Error(`XIANYU_MCP_TOKEN is required${configHint}`);
  }

  const egoMcpToken = firstNonEmpty(env.EGO_MCP_TOKEN, file.egoMcpToken);
  if (!egoMcpToken) {
    throw new Error(`EGO_MCP_TOKEN is required (set ego_mcp_token in config.yaml or EGO_MCP_TOKEN)${configHint}`);
  }

  const egoMcpUrl = firstNonEmpty(env.EGO_MCP_URL, file.egoMcpUrl) ?? "http://127.0.0.1:8787/mcp";

  let xianyuInboxPath = firstNonEmpty(env.XIANYU_INBOX_PATH, file.inboxPath) ?? "data/xianyu-inbox.json";
  if (options.baseDir && !isAbsolute(xianyuInboxPath)) {
    xianyuInboxPath = resolve(options.baseDir, xianyuInboxPath);
  }

  let xianyuWatchIntervalMs = 30_000;
  const rawWatchInterval = firstNonEmpty(env.XIANYU_WATCH_INTERVAL_MS);
  if (rawWatchInterval) {
    const parsed = Number(rawWatchInterval);
    if (!Number.isInteger(parsed) || parsed < 10_000) {
      throw new Error("Invalid XIANYU_WATCH_INTERVAL_MS value: must be an integer >= 10000");
    }
    xianyuWatchIntervalMs = parsed;
  } else if (file.watchIntervalMs !== undefined) {
    xianyuWatchIntervalMs = file.watchIntervalMs;
  }

  return {
    xianyuListen,
    xianyuToken,
    egoMcpUrl,
    egoMcpToken,
    xianyuInboxPath,
    xianyuWatchIntervalMs,
  };
}

/** Load config.yaml (creating the template on first run) and merge environment overrides. */
export function resolveAppConfig(
  env: NodeJS.ProcessEnv = process.env,
  options: { rotateToken?: boolean } = {},
): ResolvedAppConfig {
  const configPath = defaultConfigPath(env);
  const loaded = loadOrCreateConfigFile(configPath);

  const envToken = firstNonEmpty(env.XIANYU_MCP_TOKEN);
  let token = envToken ?? loaded.fileConfig.token;
  let tokenGenerated = false;
  if (options.rotateToken || !token) {
    token = generateToken();
    writeTokenToConfig(configPath, loaded.text, token);
    tokenGenerated = true;
  }

  const effectiveEnv =
    options.rotateToken && envToken ? { ...env, XIANYU_MCP_TOKEN: undefined } : env;
  const config = loadConfig(
    effectiveEnv,
    { ...loaded.fileConfig, token },
    { baseDir: dirname(configPath), configPath },
  );
  return { config, configPath, configCreated: loaded.created, tokenGenerated };
}
