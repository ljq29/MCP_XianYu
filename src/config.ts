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

export function loadConfig(env: NodeJS.ProcessEnv = process.env): AppConfig {
  const xianyuListen = env.XIANYU_MCP_LISTEN || "0.0.0.0:8788";
  parseListenAddress(xianyuListen);

  const xianyuToken = env.XIANYU_MCP_TOKEN?.trim();
  if (!xianyuToken) {
    throw new Error("XIANYU_MCP_TOKEN is required");
  }

  const egoMcpToken = env.EGO_MCP_TOKEN?.trim();
  if (!egoMcpToken) {
    throw new Error("EGO_MCP_TOKEN is required (set it in the environment or .env)");
  }

  const xianyuInboxPath = env.XIANYU_INBOX_PATH?.trim() || "data/xianyu-inbox.json";

  let xianyuWatchIntervalMs = 30_000;
  const rawWatchInterval = env.XIANYU_WATCH_INTERVAL_MS?.trim();
  if (rawWatchInterval) {
    const parsed = Number(rawWatchInterval);
    if (!Number.isInteger(parsed) || parsed < 10_000) {
      throw new Error("Invalid XIANYU_WATCH_INTERVAL_MS value: must be an integer >= 10000");
    }
    xianyuWatchIntervalMs = parsed;
  }

  return {
    xianyuListen,
    xianyuToken,
    egoMcpUrl: env.EGO_MCP_URL || "http://127.0.0.1:8787/mcp",
    egoMcpToken,
    xianyuInboxPath,
    xianyuWatchIntervalMs,
  };
}
