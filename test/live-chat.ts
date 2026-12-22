import assert from "node:assert/strict";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import type { CallToolResult } from "@modelcontextprotocol/sdk/types.js";
import type { ItemChatResult } from "../src/xianyu/chat.js";

const url = process.env.XIANYU_MCP_URL || "http://127.0.0.1:8788/mcp";
const token = process.env.XIANYU_MCP_TOKEN;
if (!token) {
  throw new Error("XIANYU_MCP_TOKEN is required for the live chat test");
}

const client = new Client({ name: "xianyu-live-chat-test", version: "0.1.0" });
const transport = new StreamableHTTPClientTransport(new URL(url), {
  requestInit: { headers: { Authorization: `Bearer ${token}` } },
});
await client.connect(transport);

function payload<T>(value: unknown): T {
  const result = value as CallToolResult;
  assert.notEqual(result.isError, true, JSON.stringify(result.content));
  if (result.structuredContent) {
    return result.structuredContent as T;
  }
  const text = result.content.find((part) => part.type === "text");
  assert.ok(text && text.type === "text");
  return JSON.parse(text.text) as T;
}

try {
  const tools = await client.listTools();
  assert.ok(tools.tools.some((tool) => tool.name === "xianyu_get_chat"));
  assert.ok(tools.tools.some((tool) => tool.name === "xianyu_send_chat_message"));

  const chat = payload<ItemChatResult>(await client.callTool({
    name: "xianyu_get_chat",
    arguments: { idOrUrl: "1100720370567", limit: 10 },
  }));
  assert.equal(chat.itemId, "1100720370567");
  assert.match(chat.url, /^https?:\/\//);
  assert.ok(Array.isArray(chat.messages));
  assert.ok(chat.messages.length <= 10);
  assert.ok(chat.messages.every((message) => message.text.length > 0));
  assert.ok(chat.messages.every((message) => ["me", "seller", "unknown"].includes(message.sender)));

  let unconfirmedRejected = false;
  try {
    const unconfirmed = await client.callTool({
      name: "xianyu_send_chat_message",
      arguments: { idOrUrl: "1100720370567", text: "不会发送的测试消息", confirm: false },
    });
    unconfirmedRejected = unconfirmed.isError === true;
  } catch {
    unconfirmedRejected = true;
  }
  assert.equal(unconfirmedRejected, true);

  console.log(JSON.stringify({
    ok: true,
    sellerName: chat.sellerName,
    conversationId: chat.conversationId,
    messageCount: chat.messages.length,
    senders: [...new Set(chat.messages.map((message) => message.sender))],
    unconfirmedSendRejected: unconfirmedRejected,
    messageSent: false,
  }, null, 2));
} finally {
  await client.close();
}
