# MCP_XianYu

HTTP MCP server that lets an agent search Xianyu (闲鱼) listings, read complete
item details, and follow or answer buyer-seller conversations through
[ego-bridge](https://github.com/ljq29/MCP_ego) driving an ego lite browser.

Xianyu is an independent project and is not affiliated with or endorsed by
Xianyu/Goofish. Use it with your own account and at your own risk.

## How it works

```
 MCP client (Kimi Code / any HTTP MCP client)
        │  Streamable HTTP + Bearer token
        ▼
 xianyu-mcp.exe (this repo)  ── MCP over HTTP ──▶  ego-bridge ──▶ ego lite browser ──▶ Xianyu
        │
        └─ data/xianyu-inbox.json (watched conversations)
```

The server exposes Streamable HTTP MCP at `/mcp` and a health check at
`/healthz`. It drives the browser only through the `nodejs` tool of a running
ego-bridge instance, so ego lite must be running and logged into Xianyu on the
same machine (or a reachable host).

Tools:

| Tool | Purpose |
| --- | --- |
| `xianyu_search` | Search listings with filters, sorting and paging |
| `xianyu_get_item` | Read full item details |
| `xianyu_get_item_skus` | Read item SKU/variant options |
| `xianyu_get_item_images` | Read item images |
| `xianyu_get_chat` | Read a conversation with a seller |
| `xianyu_send_chat_message` | Send one seller message (requires explicit confirmation) |
| `xianyu_watch_chat` | Watch a conversation for new seller messages |
| `xianyu_wait_for_messages` | Long-poll for new messages in watched conversations |
| `xianyu_read_inbox` | Read the local inbox snapshot |
| `xianyu_ack_messages` | Acknowledge inbox messages |
| `xianyu_watch_status` | Inspect watch state and failures |

## Quick start on Windows (recommended)

Download the Windows release zip from
[github.com/ljq29/MCP_XianYu/releases](https://github.com/ljq29/MCP_XianYu/releases)
and extract it. The archive contains `xianyu-mcp.exe` and
`start-xianyu-mcp.bat` side by side. No Node.js installation is needed.

1. Start ego-bridge first (`start-ego-bridge.bat` in a normal terminal) and copy
   the execute token it prints.
2. Run `xianyu-mcp.exe` (double-click, or run `start-xianyu-mcp.bat` from a
   terminal).
3. On first run the exe creates a commented `config.yaml` next to itself, fills
   in a random bearer `token`, and exits asking for `ego_mcp_token`. Edit
   `config.yaml` and set `ego_mcp_token` to the token from step 1.
4. Run `xianyu-mcp.exe` again. Once it is listening it prints the config path,
   the MCP URL, the bearer token and a ready-to-paste `mcpServers` snippet:

```json
{
  "xianyu": {
    "type": "http",
    "url": "http://127.0.0.1:8788/mcp",
    "headers": {
      "Authorization": "Bearer xy_..."
    }
  }
}
```

Add that block under `mcpServers` in your MCP client configuration (for example
Kimi Code's `~/.kimi-code/mcp.json`). Keep the console private: anyone who can
read the token can search Xianyu and message sellers as you. Press Ctrl+C to
stop the server.

## config.yaml

Everything the server needs lives in `config.yaml` next to the executable
(created from a commented template on first run). Precedence is
**environment variables > `config.yaml` > built-in defaults**.

| Key | Environment override | Default | Notes |
| --- | --- | --- | --- |
| `listen` | `XIANYU_MCP_LISTEN` | `0.0.0.0:8788` | `host:port`; use `127.0.0.1:8788` for loopback only |
| `token` | `XIANYU_MCP_TOKEN` | generated `xy_...` | Bearer token; written back into `config.yaml` when empty |
| `ego_mcp_url` | `EGO_MCP_URL` | `http://127.0.0.1:8787/mcp` | ego-bridge MCP endpoint |
| `ego_mcp_token` | `EGO_MCP_TOKEN` | — | Required; ego-bridge execute token |
| `inbox_path` | `XIANYU_INBOX_PATH` | `data/xianyu-inbox.json` | Relative paths resolve against the config file's directory |
| `watch_interval_ms` | `XIANYU_WATCH_INTERVAL_MS` | `30000` | Integer >= 10000 |

`token` is stored in **plaintext** in `config.yaml`. Keep the folder private,
and rotate it if it leaks:

- `xianyu-mcp.exe --rotate-token` (aliases: `--new-token`, `--rotate`) generates
  a new token, writes it back with all comments preserved, and uses it.
- Or delete the `token` value and restart; a new one is generated.
- Set `XIANYU_MCP_CONFIG` to use a different config file path. By default it is
  `config.yaml` next to the executable (when run from source, in the current
  directory).

## Build from source

Requires Node.js 22 or newer.

```bash
npm ci
npm test
npm run typecheck
npm run build:exe
```

`npm run build:exe` bundles `src/index.ts` into a single CommonJS script with
esbuild, generates a Node.js single-executable-application blob, copies the
running `node.exe`, and injects the blob with postject. The result is
`release/xianyu-mcp.exe` (about 85 MiB, because it embeds the Node runtime). The
exe is unsigned, so Windows SmartScreen may warn the first time.

For development without packaging:

```bash
cp .env.example .env   # set EGO_MCP_TOKEN and XIANYU_MCP_TOKEN
npm run dev            # tsx with .env
npm start              # node dist/index.js with .env
```

When run from source, `config.yaml` is still created and read from the current
directory, and environment variables (including `.env`) take precedence.

## Releases

Pushing a `v*` tag (or running the Release workflow manually) builds the exe on
`windows-latest`, packages `xianyu-mcp-<tag>-win-x64.zip` with the exe, launcher,
docs and a `.sha256` checksum, and publishes a GitHub release with notes from
`CHANGELOG.md`. CI runs typecheck and tests on Linux and Windows and builds the
exe on Windows for every push to `main` and every pull request.

## License

MIT
