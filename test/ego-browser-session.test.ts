import assert from "node:assert/strict";
import test from "node:test";
import { BrowserSession, EGO_RESULT_MARKER } from "../src/ego/browser.js";
import type { EgoMcpClient } from "../src/ego/client.js";

class FakeClient {
  active = 0;
  maxActive = 0;

  async callNodejs(script: string): Promise<string> {
    this.active += 1;
    this.maxActive = Math.max(this.maxActive, this.active);
    try {
      const match = /return "([^"]+)";/.exec(script);
      await new Promise((resolve) => setTimeout(resolve, match?.[1] === "slow" ? 30 : 10));
      return `${EGO_RESULT_MARKER}${JSON.stringify({ spaceId: 1, result: match?.[1] ?? true })}`;
    } finally {
      this.active -= 1;
    }
  }

  async close(): Promise<void> {}
}

function sessionWithFake(): { session: BrowserSession; client: FakeClient } {
  const client = new FakeClient();
  return {
    session: new BrowserSession(client as unknown as EgoMcpClient),
    client,
  };
}

test("BrowserSession serializes work assigned to the same page lane", async () => {
  const { session, client } = sessionWithFake();
  try {
    await session.execute('return "warmup";', 1000, "warmup");
    client.maxActive = 0;

    const first = session.execute('return "slow";', 1000, "p2");
    const second = session.execute('return "fast";', 1000, "p2");

    assert.deepEqual(await Promise.all([first, second]), ["slow", "fast"]);
    assert.equal(client.maxActive, 1);
  } finally {
    await session.close();
  }
});

test("BrowserSession runs independent page lanes concurrently", async () => {
  const { session, client } = sessionWithFake();
  try {
    await session.execute('return "warmup";', 1000, "warmup");
    client.maxActive = 0;

    const search = session.execute('return "search";', 1000, "p1");
    const chat = session.execute('return "chat";', 1000, "p2");

    assert.deepEqual(await Promise.all([search, chat]), ["search", "chat"]);
    assert.equal(client.maxActive, 2);
  } finally {
    await session.close();
  }
});
