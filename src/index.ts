import { loadConfig, parseListenAddress } from "./config.js";
import { BrowserSession } from "./ego/browser.js";
import { EgoMcpClient } from "./ego/client.js";
import { startHttpServer } from "./http-server.js";
import { InboxController } from "./xianyu/inbox.js";
import { XianyuService } from "./xianyu/service.js";

async function main(): Promise<void> {
  const config = loadConfig();
  const egoClient = new EgoMcpClient(config.egoMcpUrl, config.egoMcpToken);
  await egoClient.connect();

  const browser = new BrowserSession(egoClient);
  const service = new XianyuService(browser);
  const inbox = new InboxController({
    storePath: config.xianyuInboxPath,
    pollIntervalMs: config.xianyuWatchIntervalMs,
    readChat: (itemId, conversationId) => service.getChat(
      { idOrUrl: itemId, limit: 50 },
      { pageLabel: "p4", conversationId },
    ),
  });
  inbox.start();
  const http = await startHttpServer(config, service, inbox).catch(async (error: unknown) => {
    inbox.stop();
    await browser.close();
    throw error;
  });
  const { host, port } = parseListenAddress(config.xianyuListen);
  const displayHost = host === "0.0.0.0" || host === "::" ? "127.0.0.1" : host;

  console.log(`xianyu-mcp listening on ${host}:${port}`);
  console.log(`MCP: http://${displayHost}:${port}/mcp`);
  console.log(`Health: http://${displayHost}:${port}/healthz`);
  console.log(`Inbox: ${config.xianyuInboxPath} (watch interval ${config.xianyuWatchIntervalMs}ms)`);

  let closing: Promise<void> | undefined;
  const shutdown = (): Promise<void> => {
    closing ||= (async () => {
      inbox.stop();
      await http.close();
      await browser.close();
    })();
    return closing;
  };

  const onSignal = (): void => {
    void shutdown().then(
      () => process.exit(0),
      (error: unknown) => {
        console.error(error instanceof Error ? error.message : error);
        process.exit(1);
      },
    );
  };
  process.once("SIGINT", onSignal);
  process.once("SIGTERM", onSignal);
}

main().catch((error: unknown) => {
  console.error(error instanceof Error ? error.message : error);
  process.exitCode = 1;
});
