import assert from "node:assert/strict";
import test from "node:test";
import { downloadImages } from "../src/xianyu/image-content.js";

const JPEG_URL = "https://img.alicdn.com/bao/uploaded/i2/a.jpg_.webp";
const WEBP_URL = "https://img.alicdn.com/bao/uploaded/i4/b.jpg_.webp";

const JPEG_BYTES = Uint8Array.from([0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46]);
const WEBP_BYTES = Uint8Array.from([0x52, 0x49, 0x46, 0x46, 0x1a, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50]);

interface FetchCall {
  url: string;
  init: RequestInit;
}

function stubFetch(
  handler: (url: string, init: RequestInit) => Response | Promise<Response>,
): { fetchImpl: typeof fetch; calls: FetchCall[] } {
  const calls: FetchCall[] = [];
  const fetchImpl = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    const requestInit = init ?? {};
    calls.push({ url, init: requestInit });
    return handler(url, requestInit);
  }) as typeof fetch;
  return { fetchImpl, calls };
}

function imageResponse(
  bytes: Uint8Array,
  headers: Record<string, string> = { "content-type": "image/jpeg" },
): Response {
  return new Response(bytes, { status: 200, headers });
}

test("downloadImages returns base64 payloads in request order with normalized MIME types", async () => {
  const { fetchImpl, calls } = stubFetch((url) =>
    url === JPEG_URL
      ? imageResponse(JPEG_BYTES, { "content-type": "image/jpeg; charset=binary" })
      : imageResponse(WEBP_BYTES, { "content-type": "IMAGE/WEBP" }),
  );

  const images = await downloadImages([JPEG_URL, WEBP_URL], { fetchImpl });

  assert.equal(images.length, 2);
  assert.deepEqual(
    images.map((image) => image.url),
    [JPEG_URL, WEBP_URL],
  );
  assert.equal(images[0]?.mimeType, "image/jpeg");
  assert.equal(images[0]?.data, Buffer.from(JPEG_BYTES).toString("base64"));
  assert.equal(images[0]?.byteLength, JPEG_BYTES.byteLength);
  assert.equal(images[1]?.mimeType, "image/webp");
  assert.equal(images[1]?.data, Buffer.from(WEBP_BYTES).toString("base64"));
  assert.equal(images[1]?.byteLength, WEBP_BYTES.byteLength);

  assert.deepEqual(
    calls.map((call) => call.url),
    [JPEG_URL, WEBP_URL],
  );
  const headers = new Headers(calls[0]?.init.headers);
  assert.match(headers.get("user-agent") ?? "", /Mozilla\/5\.0/);
  assert.equal(headers.get("referer"), "https://www.goofish.com/");
  assert.equal(calls[0]?.init.credentials, "omit");
});

test("downloadImages returns an empty array without fetching when given no URLs", async () => {
  const { fetchImpl, calls } = stubFetch(() => imageResponse(JPEG_BYTES));

  const images = await downloadImages([], { fetchImpl });

  assert.deepEqual(images, []);
  assert.equal(calls.length, 0);
});

test("downloadImages rejects non-HTTPS URLs before fetching", async () => {
  const { fetchImpl, calls } = stubFetch(() => imageResponse(JPEG_BYTES));

  await assert.rejects(
    downloadImages(["http://img.alicdn.com/bao/uploaded/i2/a.jpg"], { fetchImpl }),
    /only https URLs are supported/,
  );
  await assert.rejects(downloadImages(["not a url"], { fetchImpl }), /invalid URL/);
  assert.equal(calls.length, 0);
});

test("downloadImages rejects when the response is not ok", async () => {
  const { fetchImpl } = stubFetch(
    () => new Response("gone", { status: 404, statusText: "Not Found", headers: { "content-type": "image/jpeg" } }),
  );

  await assert.rejects(downloadImages([JPEG_URL], { fetchImpl }), /HTTP 404 Not Found/);
});

test("downloadImages rejects unsupported or missing content types", async () => {
  const html = stubFetch(() => imageResponse(JPEG_BYTES, { "content-type": "text/html; charset=utf-8" }));
  await assert.rejects(downloadImages([JPEG_URL], { fetchImpl: html.fetchImpl }), /unsupported content type text\/html/);

  const missing = stubFetch(() => imageResponse(JPEG_BYTES, {}));
  await assert.rejects(downloadImages([JPEG_URL], { fetchImpl: missing.fetchImpl }), /unsupported content type/);
});

test("downloadImages rejects a declared content-length above the byte limit", async () => {
  const { fetchImpl, calls } = stubFetch(() =>
    imageResponse(JPEG_BYTES, { "content-type": "image/jpeg", "content-length": "4096" }),
  );

  await assert.rejects(
    downloadImages([JPEG_URL], { fetchImpl, maxBytes: 1024 }),
    /content-length 4096 exceeds the 1024 byte limit/,
  );
  assert.equal(calls.length, 1);
});

test("downloadImages rejects when the body actually exceeds the byte limit", async () => {
  const { fetchImpl } = stubFetch(() => imageResponse(JPEG_BYTES, { "content-type": "image/png" }));

  await assert.rejects(
    downloadImages([JPEG_URL], { fetchImpl, maxBytes: 4 }),
    /image exceeds the 4 byte limit/,
  );
});

test("downloadImages rejects with a timeout error when a request hangs", async () => {
  const { fetchImpl } = stubFetch(
    (_url, init) =>
      new Promise<Response>((_resolve, reject) => {
        init.signal?.addEventListener("abort", () => {
          reject(new Error("request aborted"));
        });
      }),
  );

  await assert.rejects(
    downloadImages([JPEG_URL], { fetchImpl, timeoutMs: 20 }),
    /timed out after 20ms/,
  );
});

test("downloadImages stops at the first failure so partial results are not returned", async () => {
  const { fetchImpl, calls } = stubFetch((url) =>
    url === JPEG_URL ? imageResponse(JPEG_BYTES) : new Response("nope", { status: 500 }),
  );

  await assert.rejects(downloadImages([JPEG_URL, WEBP_URL], { fetchImpl }), /HTTP 500/);
  assert.deepEqual(
    calls.map((call) => call.url),
    [JPEG_URL, WEBP_URL],
  );
});
