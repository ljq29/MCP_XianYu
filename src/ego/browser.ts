import { EgoMcpClient, EgoMcpToolError } from "./client.js";

export const TASK_SPACE_NAME = "xianyu-mcp";
export const EGO_RESULT_MARKER = "__XIANYU_MCP_EGO_RESULT__";

const FINISH_TIMEOUT_MS = 30_000;

export type EgoTaskSpaceId = string | number;

export interface EgoErrorPayload {
  name?: string;
  message: string;
  stack?: string;
}

export interface EgoExecutionPayload {
  spaceId: EgoTaskSpaceId | null;
  result?: unknown;
  error?: EgoErrorPayload;
}

export interface BrowserExecutionErrorDetails {
  spaceId?: EgoTaskSpaceId | null;
  output?: string;
  script?: string | null;
  remoteName?: string | null;
  remoteStack?: string | null;
  cause?: unknown;
}

export class BrowserExecutionError extends Error {
  readonly spaceId: EgoTaskSpaceId | null;
  readonly output: string;
  readonly script: string | null;
  readonly remoteName: string | null;
  readonly remoteStack: string | null;

  constructor(message: string, details: BrowserExecutionErrorDetails = {}) {
    super(message, details.cause === undefined ? undefined : { cause: details.cause });
    this.name = "BrowserExecutionError";
    this.spaceId = details.spaceId ?? null;
    this.output = details.output ?? "";
    this.script = details.script ?? null;
    this.remoteName = details.remoteName ?? null;
    this.remoteStack = details.remoteStack ?? null;
  }
}

export class BrowserSession {
  private readonly client: EgoMcpClient;
  private spaceId: EgoTaskSpaceId | null = null;
  private readonly queues = new Map<string, Promise<void>>();
  private firstRun: Promise<void> = Promise.resolve();
  private closed = false;

  constructor(client: EgoMcpClient) {
    this.client = client;
  }

  execute<T>(script: string, timeoutMs?: number, lane = "default"): Promise<T> {
    if (script.trim().length === 0) {
      return Promise.reject(new BrowserExecutionError("Browser script must not be empty", { script }));
    }
    if (this.closed) {
      return Promise.reject(new BrowserExecutionError("BrowserSession is closed", {
        spaceId: this.spaceId,
        script,
      }));
    }

    const previous = this.queues.get(lane) ?? Promise.resolve();
    const run = previous.then(() => this.run<T>(script, timeoutMs));
    const settled = run.then(
      () => undefined,
      () => undefined,
    );
    this.queues.set(lane, settled);
    void settled.then(() => {
      if (this.queues.get(lane) === settled) {
        this.queues.delete(lane);
      }
    });
    return run;
  }

  async checkHealth(): Promise<void> {
    if (this.closed) {
      throw new BrowserExecutionError("BrowserSession is closed", { spaceId: this.spaceId });
    }
    await this.client.checkHealth();
  }

  async close(): Promise<void> {
    if (this.closed) {
      return;
    }
    this.closed = true;
    await this.firstRun;
    await Promise.all([...this.queues.values()]);

    try {
      if (this.spaceId !== null) {
        await this.client.callNodejs(buildFinishScript(this.spaceId), FINISH_TIMEOUT_MS);
      }
    } catch {
      // Closing is best effort; a stale or handed-off space may no longer be finishable.
    } finally {
      await this.client.close();
    }
  }

  private async run<T>(script: string, timeoutMs?: number): Promise<T> {
    if (this.closed) {
      throw new BrowserExecutionError("BrowserSession is closed", {
        spaceId: this.spaceId,
        script,
      });
    }

    if (this.spaceId === null) {
      let result: T | undefined;
      let executed = false;
      const first = this.firstRun.then(async () => {
        if (this.spaceId === null) {
          result = await this.invoke<T>(script, timeoutMs);
          executed = true;
        }
      });
      this.firstRun = first.then(
        () => undefined,
        () => undefined,
      );
      await first;
      if (executed) {
        return result as T;
      }
    }

    return this.invoke<T>(script, timeoutMs);
  }

  private async invoke<T>(script: string, timeoutMs?: number): Promise<T> {
    const wrapped = buildExecuteScript(script, this.spaceId);
    let output: string;
    try {
      output = await this.client.callNodejs(wrapped, timeoutMs);
    } catch (error) {
      const diagnosticOutput = error instanceof EgoMcpToolError ? error.output : "";
      const payload = tryParsePayload(diagnosticOutput);
      if (payload?.error) {
        throw createRemoteError(payload, diagnosticOutput, script, error);
      }
      throw new BrowserExecutionError(`ego-bridge nodejs call failed: ${messageOf(error)}`, {
        spaceId: this.spaceId,
        output: diagnosticOutput,
        script,
        cause: error,
      });
    }

    let payload: EgoExecutionPayload;
    try {
      payload = parseEgoExecutionOutput(output);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      throw new BrowserExecutionError(message, {
        spaceId: this.spaceId,
        output,
        script,
        cause: error,
      });
    }

    if (payload.spaceId !== null) {
      this.spaceId = payload.spaceId;
    }
    if (payload.error) {
      throw createRemoteError(payload, output, script);
    }
    return payload.result as T;
  }
}

export function parseEgoExecutionOutput(output: string): EgoExecutionPayload {
  const lines = output.split(/\r?\n/);
  for (let index = lines.length - 1; index >= 0; index -= 1) {
    const line = lines[index] ?? "";
    const markerIndex = line.lastIndexOf(EGO_RESULT_MARKER);
    if (markerIndex === -1) {
      continue;
    }
    const json = line.slice(markerIndex + EGO_RESULT_MARKER.length).trim();
    if (json.length === 0) {
      continue;
    }
    let candidate: unknown;
    try {
      candidate = JSON.parse(json);
    } catch {
      continue;
    }
    if (isExecutionPayload(candidate)) {
      return candidate;
    }
  }

  throw new BrowserExecutionError("ego-bridge output did not contain a valid result marker", {
    output,
  });
}

function tryParsePayload(output: string): EgoExecutionPayload | null {
  if (output.length === 0) {
    return null;
  }
  try {
    return parseEgoExecutionOutput(output);
  } catch {
    return null;
  }
}

function createRemoteError(
  payload: EgoExecutionPayload,
  output: string,
  script: string,
  cause?: unknown,
): BrowserExecutionError {
  const error = payload.error;
  const remoteMessage = error?.message ?? "unknown browser script error";
  return new BrowserExecutionError(`Browser script failed: ${remoteMessage}`, {
    spaceId: payload.spaceId,
    output,
    script,
    remoteName: error?.name ?? null,
    remoteStack: error?.stack ?? null,
    cause,
  });
}

function isExecutionPayload(value: unknown): value is EgoExecutionPayload {
  if (!isRecord(value)) {
    return false;
  }
  const { spaceId } = value;
  if (!(spaceId === null || typeof spaceId === "string" || typeof spaceId === "number")) {
    return false;
  }
  if (value.error === undefined) {
    return true;
  }
  return isRecord(value.error) && typeof value.error.message === "string";
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function buildExecuteScript(body: string, savedId: EgoTaskSpaceId | null): string {
  return `(async () => {
  const __xianyuMarker = ${JSON.stringify(EGO_RESULT_MARKER)};
  const __xianyuSpaceName = ${JSON.stringify(TASK_SPACE_NAME)};
  const __xianyuSavedId = ${JSON.stringify(savedId)};

  async function __xianyuEnsurePages(task) {
    const pages = await task.pages();
    const labels = new Set(pages.map((page) => page.label));
    const unlabelled = (await task.tabs()).filter((tab) => !tab.label);
    for (const label of ["p1", "p2"]) {
      if (labels.has(label)) {
        continue;
      }
      const tab = unlabelled.shift();
      if (tab) {
        const page = await task.adopt(tab.page, { as: label });
        labels.add(page.label);
      } else {
        const page = await task.newPage();
        labels.add(page.label);
      }
    }
  }

  function __xianyuDescribeError(error) {
    if (error && typeof error === "object") {
      return {
        name: typeof error.name === "string" ? error.name : "Error",
        message: typeof error.message === "string" ? error.message : String(error),
        stack: typeof error.stack === "string" ? error.stack : undefined,
      };
    }
    return { name: "Error", message: String(error) };
  }

  let __xianyuSpaceId = null;
  try {
    const spaces = await listTaskSpaces();
    let entry = __xianyuSavedId === null
      ? undefined
      : spaces.find((space) => space.id === __xianyuSavedId);
    if (entry === undefined) {
      entry = spaces.find((space) => space.name === __xianyuSpaceName);
    }

    let task;
    if (entry === undefined) {
      task = await taskSpace(__xianyuSpaceName);
    } else if (entry.ownership === "user") {
      task = await claimTaskSpace(entry.id);
    } else if (entry.ownership === "agentDelegatedToUser") {
      task = await takeOverTaskSpace(entry.id);
    } else {
      task = await taskSpace(entry.id);
    }

    __xianyuSpaceId = task.spaceId;
    await __xianyuEnsurePages(task);

    const getPage = async (label) => {
      const pages = await task.pages();
      const existing = pages.find((page) => page.label === label);
      if (existing) {
        return existing;
      }
      const tab = (await task.tabs()).find((item) => !item.label);
      if (tab) {
        return task.adopt(tab.page, { as: label });
      }
      return task.newPage();
    };

    const result = await (async () => {
${body}
    })();

    console.log(__xianyuMarker + JSON.stringify({ spaceId: __xianyuSpaceId, result }));
  } catch (error) {
    console.log(
      __xianyuMarker + JSON.stringify({ spaceId: __xianyuSpaceId, error: __xianyuDescribeError(error) }),
    );
  }
})();`;
}

function buildFinishScript(spaceId: EgoTaskSpaceId): string {
  return `(async () => {
  const __xianyuMarker = ${JSON.stringify(EGO_RESULT_MARKER)};
  const __xianyuSpaceId = ${JSON.stringify(spaceId)};

  function __xianyuDescribeError(error) {
    if (error && typeof error === "object") {
      return {
        name: typeof error.name === "string" ? error.name : "Error",
        message: typeof error.message === "string" ? error.message : String(error),
        stack: typeof error.stack === "string" ? error.stack : undefined,
      };
    }
    return { name: "Error", message: String(error) };
  }

  try {
    const spaces = await listTaskSpaces();
    const entry = spaces.find((space) => space.id === __xianyuSpaceId);
    if (entry === undefined) {
      console.log(__xianyuMarker + JSON.stringify({ spaceId: __xianyuSpaceId, result: false }));
      return;
    }

    let task;
    if (entry.ownership === "user") {
      task = await claimTaskSpace(entry.id);
    } else if (entry.ownership === "agentDelegatedToUser") {
      task = await takeOverTaskSpace(entry.id);
    } else {
      task = await taskSpace(entry.id);
    }

    await task.finish({ keep: [] });
    console.log(__xianyuMarker + JSON.stringify({ spaceId: task.spaceId, result: true }));
  } catch (error) {
    console.log(
      __xianyuMarker + JSON.stringify({ spaceId: null, error: __xianyuDescribeError(error) }),
    );
  }
})();`;
}
