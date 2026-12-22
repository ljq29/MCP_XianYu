import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

const CLIENT_INFO = { name: "xianyu-mcp", version: "0.1.0" } as const;
const NODEJS_TOOL = "nodejs";

export class EgoMcpToolError extends Error {
  readonly tool: string;
  readonly output: string;

  constructor(tool: string, output: string, cause?: unknown) {
    super(`MCP tool "${tool}" failed: ${truncate(output)}`, cause === undefined ? undefined : { cause });
    this.name = "EgoMcpToolError";
    this.tool = tool;
    this.output = output;
  }
}

export class EgoMcpClient {
  private readonly url: URL;
  private readonly token: string;
  private client: Client | null = null;
  private transport: StreamableHTTPClientTransport | null = null;
  private connectPromise: Promise<void> | null = null;
  private connected = false;
  private generation = 0;

  constructor(url: string, token: string) {
    this.url = new URL(url);
    this.token = token;
  }

  async connect(): Promise<void> {
    if (this.connected) {
      return;
    }
    if (this.connectPromise !== null) {
      return this.connectPromise;
    }

    const promise = this.doConnect().finally(() => {
      if (this.connectPromise === promise) {
        this.connectPromise = null;
      }
    });
    this.connectPromise = promise;
    return promise;
  }

  private async doConnect(): Promise<void> {
    await this.resetConnection();
    const generation = this.generation;

    const client = new Client(CLIENT_INFO);
    const transport = new StreamableHTTPClientTransport(this.url, {
      requestInit: {
        headers: {
          Authorization: `Bearer ${this.token}`,
        },
      },
    });
    this.client = client;
    this.transport = transport;

    try {
      await client.connect(transport);
      const { tools } = await client.listTools();
      if (!tools.some((tool) => tool.name === NODEJS_TOOL)) {
        throw new Error(`server does not expose the "${NODEJS_TOOL}" tool`);
      }
      if (generation !== this.generation) {
        throw new Error("connection was closed while connecting");
      }
      this.connected = true;
    } catch (error) {
      if (this.client === client) {
        this.client = null;
        this.transport = null;
      }
      this.connected = false;
      await transport.close().catch(() => undefined);
      await client.close().catch(() => undefined);
      throw new Error(`Failed to connect to ego-bridge at ${this.url.href}: ${messageOf(error)}`, {
        cause: error,
      });
    }
  }

  async callNodejs(script: string, timeoutMs?: number): Promise<string> {
    if (script.trim().length === 0) {
      throw new Error("nodejs script must not be empty");
    }

    const args: Record<string, unknown> = { script };
    if (timeoutMs !== undefined) {
      if (!Number.isFinite(timeoutMs) || timeoutMs <= 0) {
        throw new Error(`Invalid nodejs timeout: ${timeoutMs}`);
      }
      args.timeout_ms = Math.floor(timeoutMs);
    }

    if (!this.connected) {
      await this.connect();
    }
    const client = this.client;
    if (!this.connected || client === null) {
      throw new Error("EgoMcpClient.connect() must be called before calling the nodejs tool");
    }

    let result: Awaited<ReturnType<Client["callTool"]>>;
    try {
      const requestOptions = timeoutMs === undefined ? undefined : { timeout: timeoutMs + 5_000 };
      result = await client.callTool(
        { name: NODEJS_TOOL, arguments: args },
        undefined,
        requestOptions,
      );
    } catch (error) {
      // Drop the broken connection so later calls connect fresh. Never retry the
      // failed script here: it may already have executed (e.g. sent a message).
      if (this.client === client) {
        await this.resetConnection();
      }
      throw new Error(`ego-bridge "${NODEJS_TOOL}" call failed: ${messageOf(error)}`, { cause: error });
    }

    const output = collectText(result.content);
    if (result.isError) {
      throw new EgoMcpToolError(NODEJS_TOOL, output.length > 0 ? output : "(no output)");
    }

    if (output.length === 0 && result.structuredContent !== undefined) {
      return JSON.stringify(result.structuredContent);
    }
    return output;
  }

  async checkHealth(): Promise<void> {
    if (!this.connected) {
      await this.connect();
    }
    const client = this.client;
    if (!this.connected || client === null) {
      throw new Error("ego-bridge is not connected");
    }
    try {
      const { tools } = await client.listTools();
      if (!tools.some((tool) => tool.name === NODEJS_TOOL)) {
        throw new Error(`server does not expose the "${NODEJS_TOOL}" tool`);
      }
    } catch (error) {
      if (this.client === client) {
        await this.resetConnection();
      }
      throw new Error(`ego-bridge health check failed: ${messageOf(error)}`, { cause: error });
    }
  }

  async close(): Promise<void> {
    await this.resetConnection();
  }

  private async resetConnection(): Promise<void> {
    this.generation += 1;
    this.connected = false;
    const client = this.client;
    const transport = this.transport;
    this.client = null;
    this.transport = null;
    if (transport !== null) {
      await transport.close().catch(() => undefined);
    }
    if (client !== null) {
      await client.close().catch(() => undefined);
    }
  }
}

function collectText(content: unknown): string {
  if (!Array.isArray(content)) {
    return "";
  }
  const parts: string[] = [];
  for (const item of content) {
    if (
      typeof item === "object" &&
      item !== null &&
      "type" in item &&
      item.type === "text" &&
      "text" in item &&
      typeof item.text === "string"
    ) {
      parts.push(item.text);
    }
  }
  return parts.join("\n");
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function truncate(value: string, limit = 1200): string {
  return value.length <= limit ? value : `${value.slice(0, limit)}…`;
}
