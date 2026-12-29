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
same machine (or a reachable host). If the session is not logged in, the agent
can request a QR code via `xianyu_get_login_qr` and poll the result with
`xianyu_login_status` so the user can scan with the Xianyu mobile App.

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
| `xianyu_get_login_qr` | Get a fresh login QR as terminal art (`terminalQr`), saved PNG (`imagePath`), and raw `qrText` (optional MCP image via `includeImage`) |
| `xianyu_login_status` | Check/wait (`timeoutSeconds` 1-60) for QR scan & phone confirmation (`logged_in`, `scanned_waiting_confirm`, `expired`, `verification_required`, ...) |

### Web workbench (for humans)

In `serve` / HTTP mode, open `http://<host>:8788/` (same page also served at
`/workbench` and `/setup`) in a browser:

1. Enter the server bearer token (`xy_...`, found in `config.yaml` or the startup
   console summary) into the page's login form. The token is stored in
   `sessionStorage` (or `localStorage` with "记住 Token") and sent via
   `Authorization: Bearer` headers; no browser password prompts are used. With
   `open_browser: true`, the app opens `/setup#token=...` and logs in automatically.
2. From the dashboard you can refresh the current Xianyu login state, fetch and
   scan a PNG QR code (with countdown, auto status polling and auto-refresh on
   expiry), log out of Xianyu with a two-click confirmation (clears scoped
   Xianyu/Taobao session cookies only), exit workbench login (clears the saved
   token), inspect ego/inbox watcher status, and copy the MCP client config.

Backing endpoints live under `/api/workbench/*` (all require the bearer token;
401 responses never emit `WWW-Authenticate` headers).

### QR login flow

1. `xianyu_get_login_qr` opens Xianyu's official login page in a dedicated tab of
   the ego browser and captures a fresh `codeContent` URL from the page's own
   QR-generate request. It renders the QR locally in Rust (no screenshot or
   cookie reading needed).
2. The agent prints `terminalQr` verbatim inside a Markdown code block for the
   user to scan with the Xianyu App. If the terminal QR cannot be scanned, the
   user can open `imagePath` (or the agent can pass `includeImage: true` to
   attach the PNG directly). `qrText` is a one-time login token URL and must
   not be opened with FetchURL/browser.
3. `xianyu_login_status` waits inside the browser until scan/confirmation state
   changes or `timeoutSeconds` elapses. On `logged_in`, cookies are already set
   in the shared ego lite browser profile, so other `xianyu_*` tools reuse the
   logged-in session automatically. Slider/captcha checks
   (`verification_required`) must be completed by the user in the browser window.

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
      --log-level <LEVEL>          Log level/filter, default warn (RUST_LOG env overrides)
      --open-browser [<BOOL>]      Open /setup#token=... once ready; bare flag means true (default false)
  -h, --help                       Print help
  -V, --version                    Print version
```

### Windows Terminal tab / window behavior

On Windows (for server launches: no subcommand or `serve`), startup looks at
**real visible Windows Terminal windows** (`CASCADIA_HOSTING_WINDOW_CLASS` in
Z-order) and identifies our own console's hosting WT window via
`GetConsoleWindow()` + `GetWindow(GW_OWNER)` (polling until two consecutive reads
agree to avoid pseudo-console startup timing races). If `WT_SESSION` is set but
the own host window still cannot be identified, it safely runs in place rather
than guessing a target:

1. **An existing WT window other than our own exists** → activate that target
   window and run `wt -w last new-tab` to join it as a new tab, then exit our
   original process. If Windows default-terminal delegation had temporarily
   opened a separate new WT window to host this exe, that temporary window closes
   when our original process exits — no duplicate window is left behind.
2. **No other WT window exists, but we are already inside a WT window's tab**
   (e.g. user ran us inside an existing WT tab, or default-terminal system
   already created a new WT window for us) → run directly in that tab without
   creating another window or tab.
3. **We are not in WT and no visible WT window exists** (a background
   `WindowsTerminal.exe` process with no window does not count) → run
   `wt -w new new-tab` to create a **new Windows Terminal window** and exit the
   original conhost process.

Child instances launched by us carry `--inside-wt-tab` (and `WT_SESSION`), so
they always run directly without re-launching. `--help`/`--version` and
non-server arguments never rehost. Set `XIANYU_MCP_NO_WT_TAB=1` to disable this
behavior entirely.

## Run with uvx (auto-download & cache, no manual install)

Every release publishes platform wheels containing the native binary plus a
GitHub Pages package index. Always pass `--no-index` so `uv` only uses our files
and never queries the unrelated `xianyu-mcp` package on PyPI.

- **Pinned wheel URL** (immutable URL, fastest cached startup):

```bash
# Windows stdio
uvx --no-index --from https://github.com/ljq29/MCP_XianYu/releases/download/v0.3.1/xianyu_mcp-0.3.1-py3-none-win_amd64.whl xianyu-mcp stdio
# Linux stdio (contains musl static binary)
uvx --no-index --from https://github.com/ljq29/MCP_XianYu/releases/download/v0.3.1/xianyu_mcp-0.3.1-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.musllinux_1_2_x86_64.whl xianyu-mcp stdio
# Linux HTTP server (bind 0.0.0.0 when connecting from another host/container)
uvx --no-index --from https://github.com/ljq29/MCP_XianYu/releases/download/v0.3.1/xianyu_mcp-0.3.1-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.musllinux_1_2_x86_64.whl xianyu-mcp serve --listen 0.0.0.0:8788
```

- **GitHub Pages index** (supports PEP 440 wildcard `==0.3.*` to track newest `0.3.x`):

```bash
uvx --no-index --find-links https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/ --from "xianyu-mcp==0.3.*" xianyu-mcp stdio
```

MCP client stdio config using `uvx` (on Windows `uvx` is a native `.exe`, so
`"command": "uvx"` works directly without `cmd /c`):

```json
{
  "mcpServers": {
    "xianyu": {
      "command": "uvx",
      "args": [
        "--no-index",
        "--find-links",
        "https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/",
        "--from",
        "xianyu-mcp==0.3.1",
        "xianyu-mcp",
        "stdio"
      ],
      "env": {
        "EGO_MCP_URL": "http://127.0.0.1:8787/mcp",
        "EGO_MCP_TOKEN": "<your-ego-bridge-execute-token>"
      }
    }
  }
}
```

### `stdio` mode configuration rules

| Aspect | `serve` / default HTTP mode | `stdio` mode (`xianyu-mcp stdio`) |
| --- | --- | --- |
| `config.yaml` | Read/write next to exe by default | **Never** read/written unless `--config` or `XIANYU_MCP_CONFIG` is explicitly set (then read-only) |
| HTTP bearer `token` | Auto-generated & persisted | Not used / not generated / not required |
| `EGO_MCP_TOKEN` | CLI/env > config > auto-discovery | CLI/env > (explicit `--config` file) > read-only auto-discovery |
| Inbox persistence | File at `inbox_path` | In-memory by default; set `XIANYU_INBOX_PATH` to persist |
| Missing ego credentials | Stays running, `/healthz` 503, reconnects | `initialize` & `tools/list` succeed; tool calls return `isError` with reason |
| stdout | Startup summary text + JSON | **Only** newline-delimited JSON-RPC frames (logs go to stderr) |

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
| `log_level` | `XIANYU_MCP_LOG_LEVEL`（`RUST_LOG` 也生效且最高优先） | `"warn"` | tracing `EnvFilter` 字符串，如 `warn`、`info`、`debug` 或 `warn,xianyu_mcp=debug`；日志写 stderr，启动摘要写 stdout |
| `open_browser` | `XIANYU_MCP_OPEN_BROWSER`（`XIANYU_MCP_NO_BROWSER=1` 可强制关闭） | `false` | 默认不自动打开浏览器；设为 `true` 或服务就绪后自动打开本地 `/setup#token=...` 页面 |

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
Clippy and tests, builds Windows `xianyu-mcp.exe` (+ `.sha256` and zip bundle)
and Linux musl static `xianyu-mcp-linux-x64` (+ `.sha256`, tested in Alpine),
builds and verifies `uvx` wheel packages for both platforms before publishing
them to the GitHub Release, and deploys a PEP 503 simple index to GitHub Pages
(`https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/`). Release notes come
from `CHANGELOG.md` and include copy-paste `uvx` commands. CI runs
formatting, Clippy, tests on Ubuntu and Windows and builds the release exe on
Windows for every push to `main` and every pull request.

## License

MIT
