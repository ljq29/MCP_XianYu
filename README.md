# MCP_XianYu

HTTP MCP server that lets an agent search Xianyu (闲鱼) listings, read complete
item details, and follow or answer buyer-seller conversations through
[ego-bridge](https://github.com/ljq29/MCP_ego) driving an ego lite browser.

Implemented in Rust (`tokio`, `axum`, `reqwest`) as a native standalone binary.
No Node.js installation is needed to run it.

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
| `xianyu_search` | Search listings by keyword (`page` 1-50, `limit` 1-30) |
| `xianyu_get_item` | Read full item details |
| `xianyu_get_item_skus` | Read item SKU/variant options |
| `xianyu_get_item_images` | Download item images (up to 4) |
| `xianyu_get_chat` | Read a conversation with a seller |
| `xianyu_send_chat_message` | Send one seller message (requires explicit confirmation) |
| `xianyu_watch_chat` | Watch a conversation for new seller messages |
| `xianyu_wait_for_messages` | Long-poll for new messages in watched conversations |
| `xianyu_read_inbox` | Read the local inbox snapshot |
| `xianyu_ack_messages` | Acknowledge inbox messages |
| `xianyu_watch_status` | Inspect watch state and failures |

## Quick start on Windows (recommended)

Download the single `xianyu-mcp.exe` file from
[github.com/ljq29/MCP_XianYu/releases](https://github.com/ljq29/MCP_XianYu/releases)
and put it in any folder. Only this one file is needed — no zip extraction, no
Node.js installation and no Visual C++ Redistributable required (the MSVC C
runtime is linked statically). (You can also grab the zip bundle, which
includes `start-xianyu-mcp.bat` and docs.)

On first run `xianyu-mcp.exe` automatically creates a commented `config.yaml`
next to itself and fills in a random `xy_...` bearer token (written back with
comments preserved via `yaml-edit`).

1. Start ego-bridge (`start-ego-bridge.bat` in a normal terminal, or run
   `ego-bridge serve`). You normally do **not** need to copy its token manually:
   when `ego_mcp_token` is empty, `xianyu-mcp` auto-discovers a verified execute
   token from a local ego-bridge `config.yaml` (plaintext `token`) or legacy
   DPAPI `.token.dpapi` files cross-checked by SHA-256 and `execute`/`admin`
   scope in `tokens.json` (readonly tokens are never used). It also reads the
   bridge `listen` address to find `/mcp` and falls back to
   `http://127.0.0.1:8787/mcp`.
2. Double-click `xianyu-mcp.exe` or run it from a terminal. It stays running
   and immediately starts its MCP HTTP server **even if ego-bridge is not up
   yet or no token has been found** (`/healthz` then returns `503` with
   `ego: "error"`). Once ego-bridge starts or credentials become available it
   connects automatically on health/tool checks — no process restart needed.
3. It prints the config path, MCP URL, bearer token and a ready-to-paste
   `mcpServers` snippet:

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

### Command line options

Like `ego-bridge`, running with no subcommand or with `serve` starts the
server. `--help` / `-h` and `--version` / `-V` print help or version and exit
immediately — they never create `config.yaml` and never rehost into Windows
Terminal.

```text
xianyu-mcp [OPTIONS] [serve]

Options:
      --config <PATH>              Config file path (default: config.yaml next to exe)
      --listen <HOST:PORT>         Bind address (env XIANYU_MCP_LISTEN)
      --token <TOKEN>              MCP bearer token (env XIANYU_MCP_TOKEN)
      --ego-mcp-url <URL>          ego-bridge MCP URL (env EGO_MCP_URL)
      --ego-mcp-token <TOKEN>      Pin ego-bridge token; empty auto-discovers (env EGO_MCP_TOKEN)
      --inbox-path <PATH>          Inbox JSON path (env XIANYU_INBOX_PATH)
      --watch-interval-ms <MS>     Watch interval >= 10000 (env XIANYU_WATCH_INTERVAL_MS)
      --rotate-token               Alias: --new-token, --rotate; regenerate MCP token
  -h, --help                       Print help
  -V, --version                    Print version
```

### Windows Terminal tab hand-off

On Windows, `xianyu-mcp.exe` checks **once at startup** whether a Windows
Terminal window was already running *before* this process started:

- Already inside a Windows Terminal tab (`WT_SESSION` is set), or started with
  the internal `--inside-wt-tab` marker: runs directly in that tab, never
  spawning another tab.
- Not inside WT, but an existing `WindowsTerminal.exe` process predates this
  process's start time: runs `wt -w last new-tab --title xianyu-mcp --inheritEnvironment ...`
  to place a tab running the same exe in the most recently used WT window and
  exits the original console. Environment overrides are inherited through WT's
  commandline environment hand-off.
- No Windows Terminal existed when this process started (even if WT is opened
  later or spawned during startup): simply runs in the current console and
  never moves itself afterwards.
- Only server launches qualify: `--help`, `--version` and other/unknown
  subcommands never rehost into a Windows Terminal tab.

Set `XIANYU_MCP_NO_WT_TAB=1` to disable this hand-off. Double-clicking the exe
when Windows Terminal is your Windows default terminal already opens it in a
WT tab, in which case `WT_SESSION` keeps it running directly there.

## config.yaml

Everything the server needs lives in `config.yaml` next to the executable
(created from a commented template on first run). Precedence is
**CLI flags > environment variables > `config.yaml` > built-in defaults**.

| Key | Environment override | Default | Notes |
| --- | --- | --- | --- |
| `listen` | `XIANYU_MCP_LISTEN` | `0.0.0.0:8788` | `host:port`; use `127.0.0.1:8788` for loopback only |
| `token` | `XIANYU_MCP_TOKEN` | generated `xy_...` | Bearer token; written back into `config.yaml` when empty |
| `ego_mcp_url` | `EGO_MCP_URL` | `http://127.0.0.1:8787/mcp` | ego-bridge MCP endpoint (also auto-probed from bridge config `listen`) |
| `ego_mcp_token` | `EGO_MCP_TOKEN` | auto-discovered | Optional; leave empty to auto-discover & follow rotated tokens. Edits apply live without restart |
| `inbox_path` | `XIANYU_INBOX_PATH` | `data/xianyu-inbox.json` | Relative paths resolve against the config file's directory |
| `watch_interval_ms` | `XIANYU_WATCH_INTERVAL_MS` | `30000` | Integer >= 10000 |

`token` is stored in **plaintext** in `config.yaml`. Keep the folder private,
and rotate it if it leaks:

- `xianyu-mcp.exe --rotate-token` (aliases: `--new-token`, `--rotate`) generates
  a new token, writes it back with all comments preserved, and uses it.
- Or delete the `token` value and restart; a new one is generated.
- Set `XIANYU_MCP_CONFIG` to use a different config file path. By default it is
  `config.yaml` in the same directory as `xianyu-mcp.exe`.

Environment variables are read from the process environment (export them in
PowerShell or your shell before launching the exe; `.env` files are not loaded
automatically).

## Build from source

Requires a Rust stable toolchain (install via [rustup](https://rustup.rs/)).
On Windows the MSVC toolchain uses the Visual Studio C++ build tools.

```bash
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo build --release
```

The native executable is written to `target/release/xianyu-mcp.exe` (or
`target/release/xianyu-mcp` on Linux). `start-xianyu-mcp.bat` finds it next to
itself, in `release\`, in `target\release\`, on `PATH`, or builds it with Cargo.

For development you can also run it directly with environment overrides:

```powershell
$env:XIANYU_MCP_CONFIG = "C:\\path\\to\\dev-config.yaml"
$env:EGO_MCP_TOKEN = "your-ego-bridge-token"
cargo run
```

## Releases

Pushing a `v*` tag (or running the Release workflow manually) runs formatting,
Clippy and tests, builds the exe on `windows-latest`, publishes standalone
`xianyu-mcp.exe` + `xianyu-mcp.exe.sha256` and a
`xianyu-mcp-<tag>-win-x64.zip` bundle (with launcher, docs and `.sha256`), with
notes from `CHANGELOG.md`. CI runs
formatting, Clippy, tests on Ubuntu and Windows and builds the release exe on
Windows for every push to `main` and every pull request.

## License

MIT
