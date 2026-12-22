import assert from "node:assert/strict";
import test from "node:test";
import { BrowserExecutionError, EGO_RESULT_MARKER, parseEgoExecutionOutput } from "../src/ego/browser.js";

test("parses the result marker from stderr-wrapped MCP output", () => {
  const output = `[stderr]\n${EGO_RESULT_MARKER}{"spaceId":7,"result":{"label":"p1"}}\r\n\r\n`;

  const payload = parseEgoExecutionOutput(output);

  assert.equal(payload.spaceId, 7);
  assert.deepEqual(payload.result, { label: "p1" });
  assert.equal(payload.error, undefined);
});

test("accepts a missing result key", () => {
  const payload = parseEgoExecutionOutput(`${EGO_RESULT_MARKER}{"spaceId":"space-1"}`);

  assert.equal(payload.spaceId, "space-1");
  assert.equal(payload.result, undefined);
});

test("parses an error marker even without a resolved space id", () => {
  const output = `noise\n${EGO_RESULT_MARKER}{"spaceId":null,"error":{"name":"Error","message":"boom","stack":"Error: boom"}}`;

  const payload = parseEgoExecutionOutput(output);

  assert.equal(payload.spaceId, null);
  assert.equal(payload.error?.message, "boom");
  assert.equal(payload.error?.stack, "Error: boom");
});

test("uses the last valid marker when earlier output contains marker-like text", () => {
  const output = [
    `${EGO_RESULT_MARKER}{not json}`,
    `page text mentioning ${EGO_RESULT_MARKER} but not a payload`,
    `${EGO_RESULT_MARKER}{"spaceId":3,"result":42}`,
  ].join("\n");

  const payload = parseEgoExecutionOutput(output);

  assert.equal(payload.spaceId, 3);
  assert.equal(payload.result, 42);
});

test("rejects output without a marker", () => {
  assert.throws(
    () => parseEgoExecutionOutput("[stderr]\nplain output"),
    (error: unknown) =>
      error instanceof BrowserExecutionError &&
      /result marker/.test(error.message) &&
      error.output === "[stderr]\nplain output",
  );
});

test("rejects a marker followed by invalid JSON", () => {
  assert.throws(
    () => parseEgoExecutionOutput(`${EGO_RESULT_MARKER}{"spaceId":`),
    /result marker/,
  );
});
