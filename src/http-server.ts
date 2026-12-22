import { randomUUID, timingSafeEqual } from "node:crypto";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { StreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/streamableHttp.js";
import { parseListenAddress, type AppConfig } from "./config.js";
import { createMcpServer, redactSecrets, SERVER_NAME, SERVER_VERSION } from "./mcp-server.js";
import type { InboxController } from "./xianyu/inbox.js";
import type { XianyuToolService } from "./xianyu/types.js";

export interface HttpServerHandle {
  /** Server instance used for inspection; every session owns its own instance bound to its transport. */
  readonly server: McpServer;
  readonly httpServer: Server;
  readonly host: string;
  readonly port: number;
  /** Base url such as http://127.0.0.1:8788. */
  readonly url: string;
  /** Streamable HTTP endpoint such as http://127.0.0.1:8788/mcp. */
  readonly mcpUrl: string;
  close(): Promise<void>;
}

export interface HttpServerOptions {
  /** Idle time after which a session is closed and removed. Defaults to 30 minutes. */
  sessionIdleTimeoutMs?: number;
  /** How often idle sessions are swept. Defaults to min(60s, idle timeout / 2), at least 20ms. */
  sessionSweepIntervalMs?: number;
}

type HealthCheckableService = XianyuToolService & { checkHealth?: () => Promise<void> };

interface SessionEntry {
  server: McpServer;
  transport: StreamableHTTPServerTransport;
  dispose: () => Promise<void>;
  lastActivityAt: number;
  activeRequests: number;
}

const DEFAULT_SESSION_IDLE_TIMEOUT_MS = 30 * 60 * 1000;
const DEFAULT_MAX_SWEEP_INTERVAL_MS = 60_000;

function displayHost(host: string): string {
  if (host === "0.0.0.0") {
    return "127.0.0.1";
  }
  if (host === "::" || host === "0:0:0:0:0:0:0:0") {
    return "[::1]";
  }
  return host.includes(":") && !host.startsWith("[") ? `[${host}]` : host;
}

function sendJson(
  res: ServerResponse,
  status: number,
  body: unknown,
  headers: Record<string, string> = {},
): void {
  const payload = JSON.stringify(body);
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "content-length": Buffer.byteLength(payload),
    "cache-control": "no-store",
    ...headers,
  });
  res.end(payload);
}

function jsonRpcError(code: number, message: string): unknown {
  return { jsonrpc: "2.0", error: { code, message }, id: null };
}

function isAuthorized(req: IncomingMessage, token: string): boolean {
  const header = req.headers.authorization;
  if (typeof header !== "string") {
    return false;
  }
  const match = /^Bearer\s+(.+)$/i.exec(header.trim());
  if (!match) {
    return false;
  }
  const provided = Buffer.from(match[1], "utf8");
  const expected = Buffer.from(token, "utf8");
  return provided.length === expected.length && timingSafeEqual(provided, expected);
}

function readSessionId(req: IncomingMessage): string | undefined {
  const header = req.headers["mcp-session-id"];
  if (typeof header === "string" && header.trim() !== "") {
    return header.trim();
  }
  return undefined;
}

function messageOf(error: unknown): string {
  return redactSecrets(error instanceof Error ? error.message : String(error));
}

export async function startHttpServer(
  config: AppConfig,
  service: XianyuToolService,
  inbox: InboxController,
  options: HttpServerOptions = {},
): Promise<HttpServerHandle> {
  const { host, port } = parseListenAddress(config.xianyuListen);
  const token = config.xianyuToken;
  const baseServer = createMcpServer(service, inbox);
  const sessions = new Map<string, SessionEntry>();
  let closing = false;

  const idleTimeoutMs = options.sessionIdleTimeoutMs ?? DEFAULT_SESSION_IDLE_TIMEOUT_MS;
  if (!Number.isFinite(idleTimeoutMs) || idleTimeoutMs <= 0) {
    throw new Error(`Invalid sessionIdleTimeoutMs: ${idleTimeoutMs}`);
  }
  const sweepIntervalMs =
    options.sessionSweepIntervalMs ??
    Math.min(DEFAULT_MAX_SWEEP_INTERVAL_MS, Math.max(20, Math.floor(idleTimeoutMs / 2)));
  if (!Number.isFinite(sweepIntervalMs) || sweepIntervalMs <= 0) {
    throw new Error(`Invalid sessionSweepIntervalMs: ${sweepIntervalMs}`);
  }

  const sendUnauthorized = (res: ServerResponse): void => {
    sendJson(
      res,
      401,
      { error: "unauthorized", message: "A valid bearer token is required (Authorization: Bearer <token>)" },
      { "www-authenticate": 'Bearer realm="xianyu"' },
    );
  };

  const withActivity = async (entry: SessionEntry, run: () => Promise<void>): Promise<void> => {
    entry.activeRequests += 1;
    entry.lastActivityAt = Date.now();
    try {
      await run();
    } finally {
      entry.activeRequests = Math.max(0, entry.activeRequests - 1);
      entry.lastActivityAt = Date.now();
    }
  };

  const createSession = async (
    req: IncomingMessage,
    res: ServerResponse,
  ): Promise<void> => {
    const entry = {
      lastActivityAt: Date.now(),
      activeRequests: 0,
    } as SessionEntry;
    let disposed = false;

    const transport = new StreamableHTTPServerTransport({
      sessionIdGenerator: () => randomUUID(),
      enableJsonResponse: true,
      onsessioninitialized: (sessionId) => {
        entry.lastActivityAt = Date.now();
        sessions.set(sessionId, entry);
      },
    });

    const server = createMcpServer(service, inbox);
    entry.server = server;
    entry.transport = transport;

    const dispose = async (): Promise<void> => {
      if (disposed) {
        return;
      }
      disposed = true;
      const sessionId = transport.sessionId;
      if (sessionId !== undefined) {
        sessions.delete(sessionId);
      }
      try {
        await server.close();
      } catch {
        // Closing an already closed session is not an error worth reporting.
      }
    };
    entry.dispose = dispose;

    transport.onclose = () => {
      void dispose();
    };
    transport.onerror = (error) => {
      console.error(`[xianyu-mcp] session error: ${error.message}`);
    };

    await server.connect(transport);
    await withActivity(entry, () => transport.handleRequest(req, res));

    // The request was rejected before a session was created (bad initialize
    // payload, unsupported protocol version, ...): release it immediately.
    if (transport.sessionId === undefined) {
      await dispose();
      try {
        await transport.close();
      } catch {
        // No session state to release.
      }
    }
  };

  const handleMcpRequest = async (req: IncomingMessage, res: ServerResponse): Promise<void> => {
    if (!isAuthorized(req, token)) {
      sendUnauthorized(res);
      return;
    }

    const method = req.method ?? "GET";
    if (method !== "POST" && method !== "GET" && method !== "DELETE") {
      sendJson(res, 405, jsonRpcError(-32000, "Method not allowed"), { allow: "GET, POST, DELETE" });
      return;
    }

    if (method === "POST") {
      const sessionId = readSessionId(req);
      if (sessionId === undefined) {
        await createSession(req, res);
        return;
      }
      const entry = sessions.get(sessionId);
      if (!entry) {
        sendJson(res, 404, jsonRpcError(-32001, "Session not found"));
        return;
      }
      await withActivity(entry, () => entry.transport.handleRequest(req, res));
      return;
    }

    const sessionId = readSessionId(req);
    if (sessionId === undefined) {
      sendJson(res, 400, jsonRpcError(-32000, "Bad Request: Mcp-Session-Id header is required"));
      return;
    }
    const entry = sessions.get(sessionId);
    if (!entry) {
      sendJson(res, 404, jsonRpcError(-32001, "Session not found"));
      return;
    }
    await withActivity(entry, () => entry.transport.handleRequest(req, res));
  };

  const sweepIdleSessions = (): void => {
    if (closing) {
      return;
    }
    const now = Date.now();
    for (const [sessionId, entry] of [...sessions]) {
      if (entry.activeRequests > 0) {
        continue;
      }
      if (now - entry.lastActivityAt < idleTimeoutMs) {
        continue;
      }
      sessions.delete(sessionId);
      void entry.dispose()
        .catch(() => undefined)
        .then(() => entry.transport.close())
        .catch(() => undefined);
    }
  };

  const sweepTimer = setInterval(sweepIdleSessions, sweepIntervalMs);
  if (typeof sweepTimer.unref === "function") {
    sweepTimer.unref();
  }

  const healthService = service as HealthCheckableService;

  const httpServer = createServer((req, res) => {
    void (async () => {
      const path = new URL(req.url ?? "/", "http://localhost").pathname;

      if (path === "/healthz") {
        if (req.method !== "GET") {
          sendJson(res, 405, { error: "method_not_allowed" }, { allow: "GET" });
          return;
        }

        let inboxStatus: "ok" | "error" = "ok";
        let inboxError: string | undefined;
        try {
          await inbox.status();
        } catch (error) {
          inboxStatus = "error";
          inboxError = messageOf(error);
        }

        let egoStatus: "ok" | "error" | "unchecked" = "unchecked";
        let egoError: string | undefined;
        if (typeof healthService.checkHealth === "function") {
          try {
            await healthService.checkHealth();
            egoStatus = "ok";
          } catch (error) {
            egoStatus = "error";
            egoError = messageOf(error);
          }
        }

        const healthy = inboxStatus === "ok" && egoStatus !== "error";
        sendJson(res, healthy ? 200 : 503, {
          status: healthy ? "ok" : "error",
          name: SERVER_NAME,
          version: SERVER_VERSION,
          sessions: sessions.size,
          inbox: inboxStatus,
          ego: egoStatus,
          ...(inboxError !== undefined ? { inboxError } : {}),
          ...(egoError !== undefined ? { egoError } : {}),
        });
        return;
      }

      if (path === "/mcp") {
        await handleMcpRequest(req, res);
        return;
      }

      sendJson(res, 404, { error: "not_found" });
    })().catch((error: unknown) => {
      const message = error instanceof Error ? error.message : String(error);
      console.error(`[xianyu-mcp] request failed: ${message}`);
      if (!res.headersSent) {
        sendJson(res, 500, jsonRpcError(-32603, "Internal server error"));
      } else {
        res.destroy();
      }
    });
  });

  await new Promise<void>((resolve, reject) => {
    const onError = (error: Error): void => {
      httpServer.off("listening", onListening);
      clearInterval(sweepTimer);
      reject(error);
    };
    const onListening = (): void => {
      httpServer.off("error", onError);
      resolve();
    };
    httpServer.once("error", onError);
    httpServer.once("listening", onListening);
    httpServer.listen(port, host);
  });

  const address = httpServer.address();
  const actualPort = typeof address === "object" && address !== null ? address.port : port;
  const url = `http://${displayHost(host)}:${actualPort}`;

  let closePromise: Promise<void> | undefined;
  const close = (): Promise<void> => {
    if (closePromise) {
      return closePromise;
    }
    closing = true;
    clearInterval(sweepTimer);
    closePromise = (async () => {
      await Promise.allSettled([...sessions.values()].map((entry) => entry.transport.close()));
      sessions.clear();
      await baseServer.close().catch(() => undefined);

      if (httpServer.listening) {
        const closed = new Promise<void>((resolve) => {
          httpServer.close(() => resolve());
        });
        httpServer.closeAllConnections();
        await closed;
      }
    })();
    return closePromise;
  };

  httpServer.on("close", () => {
    if (!closing) {
      void close();
    }
  });

  return {
    server: baseServer,
    httpServer,
    host,
    port: actualPort,
    url,
    mcpUrl: `${url}/mcp`,
    close,
  };
}
