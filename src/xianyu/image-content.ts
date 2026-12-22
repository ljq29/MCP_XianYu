export interface DownloadedImage {
  url: string;
  mimeType: string;
  data: string;
  byteLength: number;
}

export interface DownloadImagesOptions {
  maxBytes?: number;
  timeoutMs?: number;
  fetchImpl?: typeof fetch;
}

const DEFAULT_MAX_BYTES = 5 * 1024 * 1024;
const DEFAULT_TIMEOUT_MS = 15_000;
const ALLOWED_MIME_TYPES = new Set(["image/jpeg", "image/png", "image/webp"]);
const REQUEST_HEADERS: Record<string, string> = {
  "user-agent":
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36",
  referer: "https://www.goofish.com/",
  accept: "image/jpeg,image/png,image/webp,*/*;q=0.8",
};

export async function downloadImages(
  urls: readonly string[],
  options: DownloadImagesOptions = {},
): Promise<DownloadedImage[]> {
  const maxBytes = options.maxBytes ?? DEFAULT_MAX_BYTES;
  const timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS;
  const fetchImpl = options.fetchImpl ?? fetch;

  if (!Number.isFinite(maxBytes) || maxBytes <= 0) {
    throw new Error(`maxBytes must be a positive number, got ${String(maxBytes)}`);
  }
  if (!Number.isFinite(timeoutMs) || timeoutMs <= 0) {
    throw new Error(`timeoutMs must be a positive number, got ${String(timeoutMs)}`);
  }

  const images: DownloadedImage[] = [];
  for (const url of urls) {
    assertHttpsUrl(url);
    images.push(await downloadOne(url, maxBytes, timeoutMs, fetchImpl));
  }
  return images;
}

function assertHttpsUrl(url: string): void {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    throw new Error(`image download failed: invalid URL ${describeUrl(url)}`);
  }
  if (parsed.protocol !== "https:") {
    throw new Error(
      `image download failed: only https URLs are supported, got ${describeUrl(url)}`,
    );
  }
}

function downloadOne(
  url: string,
  maxBytes: number,
  timeoutMs: number,
  fetchImpl: typeof fetch,
): Promise<DownloadedImage> {
  const label = `image download failed for ${describeUrl(url)}`;
  return withTimeout(
    async (signal) => {
      let response: Response;
      try {
        response = await fetchImpl(url, {
          method: "GET",
          headers: REQUEST_HEADERS,
          credentials: "omit",
          redirect: "follow",
          signal,
        });
      } catch (error) {
        throw new Error(`${label}: request failed: ${messageOf(error)}`, { cause: error });
      }

      if (!response.ok) {
        const statusText = response.statusText === "" ? "" : ` ${response.statusText}`;
        throw new Error(`${label}: HTTP ${response.status}${statusText}`);
      }

      const mimeType = normalizeContentType(response.headers.get("content-type"));
      if (mimeType === null) {
        throw new Error(
          `${label}: unsupported content type ${response.headers.get("content-type") ?? "(missing)"}`,
        );
      }

      const contentLength = parseContentLength(response.headers.get("content-length"));
      if (contentLength !== null && contentLength > maxBytes) {
        throw new Error(
          `${label}: content-length ${contentLength} exceeds the ${maxBytes} byte limit`,
        );
      }

      const bytes = await readBody(response, maxBytes, label, signal);
      return {
        url,
        mimeType,
        data: Buffer.from(bytes).toString("base64"),
        byteLength: bytes.byteLength,
      };
    },
    timeoutMs,
    label,
  );
}

async function readBody(
  response: Response,
  maxBytes: number,
  label: string,
  signal: AbortSignal,
): Promise<Uint8Array> {
  if (response.body === null) {
    const bytes = new Uint8Array(await response.arrayBuffer());
    if (bytes.byteLength > maxBytes) {
      throw new Error(`${label}: image exceeds the ${maxBytes} byte limit`);
    }
    return bytes;
  }

  const reader = response.body.getReader();
  const cancel = (): void => {
    void reader.cancel().catch(() => undefined);
  };
  signal.addEventListener("abort", cancel, { once: true });

  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) {
        break;
      }
      if (value === undefined) {
        continue;
      }
      total += value.byteLength;
      if (total > maxBytes) {
        await reader.cancel().catch(() => undefined);
        throw new Error(`${label}: image exceeds the ${maxBytes} byte limit`);
      }
      chunks.push(value);
    }
  } finally {
    signal.removeEventListener("abort", cancel);
  }

  const bytes = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return bytes;
}

async function withTimeout<T>(
  task: (signal: AbortSignal) => Promise<T>,
  timeoutMs: number,
  label: string,
): Promise<T> {
  const controller = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(() => {
      controller.abort();
      reject(new Error(`${label}: timed out after ${timeoutMs}ms`));
    }, timeoutMs);
  });

  try {
    return await Promise.race([task(controller.signal), timeout]);
  } finally {
    if (timer !== undefined) {
      clearTimeout(timer);
    }
  }
}

function normalizeContentType(value: string | null): string | null {
  if (value === null) {
    return null;
  }
  const mimeType = value.split(";")[0]?.trim().toLowerCase() ?? "";
  return ALLOWED_MIME_TYPES.has(mimeType) ? mimeType : null;
}

function parseContentLength(value: string | null): number | null {
  if (value === null || value.trim() === "") {
    return null;
  }
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
}

function describeUrl(url: string): string {
  try {
    const parsed = new URL(url);
    return `${parsed.origin}${parsed.pathname}`;
  } catch {
    return "(invalid URL)";
  }
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
