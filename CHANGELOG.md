# Changelog

## v0.4.1

### Added

- **Human-friendly web workbench at `/`, `/setup` and `/workbench`**:
  - Magpie-style in-page token login form (password input + submit button, no
    `window.prompt` and no HTTP Basic Auth browser popups). Token is stored in
    `sessionStorage` by default (or `localStorage` if "记住 Token" is checked) and
    sent as `Authorization: Bearer` on API requests. Also auto-logs in from
    `#token=...` fragments and strips them from the address bar.
  - Refresh Xianyu login state, generate/refresh a PNG QR code in the page with
    countdown and automatic status polling (auto-refreshes once on expiry), and
    log out of Xianyu (`下线闲鱼账号`) with an inline two-click confirmation that
    clears only scoped Xianyu/Taobao session cookies (never profile-wide cookie
    clears). Separate button to exit the workbench session (clears saved token).
  - Server/ego health, watcher status and pending inbox preview, and a copyable
    MCP client config snippet.
  - New token-protected JSON APIs under `/api/workbench/*`; 401 responses never
    include `WWW-Authenticate` headers, and page HTML never embeds the server token.

## v0.4.0

### Added

- **QR code login tools (`xianyu_get_login_qr`, `xianyu_login_status`)**: when
  Xianyu needs login or the browser session expires, the agent can request a
  fresh login QR directly from the official Xianyu login page in ego lite.
  - `xianyu_get_login_qr` returns pre-rendered terminal QR art (`terminalQr`),
    a saved PNG path (`imagePath`), and the raw encoded URL (`qrText`), with an
    optional MCP image attachment (`includeImage: true`). Terminal QR and PNG
    are rendered in Rust with `qrcode`/`image` from the QR-generate response's
    `codeContent` (no canvas `toDataURL` or cookie reading required).
  - `xianyu_login_status` long-polls the official login page's own QR status
    updates (`timeoutSeconds` 1-60) and reports `waiting_scan`,
    `scanned_waiting_confirm`, `logged_in`, `expired`,
    `verification_required`, or `no_active_qr`. On `logged_in` the session is
    already shared by all other Xianyu tools in the ego lite browser.

## v0.3.1

### Added

- **`stdio` run mode (`xianyu-mcp stdio`)**: the same native binary now serves
  both Streamable HTTP MCP (default / `serve`) and newline-delimited JSON-RPC
  MCP over stdin/stdout (`stdio`). In stdio mode stdout carries only protocol
  frames (logs and status go to stderr); stdin EOF exits cleanly (`0`).
- **Linux prebuilt binary on Releases**: every release builds and attaches
  `xianyu-mcp-linux-x64` (musl static binary for HTTP `serve` or `stdio`,
  working on glibc and musl Linux distributions) with `.sha256`.
- **Native-binary wheels on every release**: each release builds and attaches
  Windows and Linux wheel packages containing the native binary, and deploys
  a GitHub Pages PEP 503 index (`https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/`)
  so `uvx` can resolve version wildcards and exact pins. Wheels are invoked
  with `--no-index` so they never touch PyPI.

### How to run with uvx

Pin an exact wheel URL (fastest cached startup, immutable URL):

```bash
# Windows (stdio)
uvx --no-index --from https://github.com/ljq29/MCP_XianYu/releases/download/v0.3.1/xianyu_mcp-0.3.1-py3-none-win_amd64.whl xianyu-mcp stdio
# Linux (stdio; wheel bundles the musl static binary)
uvx --no-index --from https://github.com/ljq29/MCP_XianYu/releases/download/v0.3.1/xianyu_mcp-0.3.1-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.musllinux_1_2_x86_64.whl xianyu-mcp stdio
# Linux HTTP server
uvx --no-index --from https://github.com/ljq29/MCP_XianYu/releases/download/v0.3.1/xianyu_mcp-0.3.1-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.musllinux_1_2_x86_64.whl xianyu-mcp serve --listen 0.0.0.0:8788
```

Or use the GitHub Pages index (supports PEP 440 wildcard `==0.3.*` or exact `==`):

```bash
# Latest within the 0.3.x series
uvx --no-index --find-links https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/ --from "xianyu-mcp==0.3.*" xianyu-mcp stdio
# Exact pinned version via the index
uvx --no-index --find-links https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/ --from "xianyu-mcp==0.3.1" xianyu-mcp stdio
```

MCP client stdio config using `uvx` (Windows uses `uvx.exe` directly, no `cmd /c` needed):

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

### stdio configuration behavior

- By default `stdio` **never reads, creates or writes `config.yaml`** and never
  generates/checks an HTTP bearer token. Only when `--config <path>` or
  `XIANYU_MCP_CONFIG` is explicitly provided is that file read (never written).
- `EGO_MCP_URL` / `EGO_MCP_TOKEN` come from env or CLI flags; an empty
  `EGO_MCP_TOKEN` falls back to read-only local auto-discovery.
- Inbox is **in-memory by default** (zero disk files) unless `XIANYU_INBOX_PATH`
  is set, which enables normal file persistence.
- If ego-bridge credentials are missing or bridge is down, stdio `initialize`
  and `tools/list` still succeed and tool calls return structured `isError`
  results with actionable messages instead of killing the process.

## v0.2.7

### Added

- **Configurable log level (`log_level`)**: runtime logs use `tracing` +
  `tracing-subscriber` (`EnvFilter`, like ego-bridge's `init_tracing`) written to
  stderr so stdout's startup JSON stays clean. Default is `"warn"` (quiet — no
  INFO spam). Priority: `RUST_LOG` env > `--log-level` / `XIANYU_MCP_LOG_LEVEL` >
  `config.yaml` `log_level` > `"warn"`. Supports directives like `warn` or
  `info,xianyu_mcp=debug`. Reconnect failures emit one `warn` when entering the
  failed state and `debug` on repeated retries so `warn` never floods.
- **`open_browser` option (default `false`)**: matching ego-bridge's `open_browser`,
  disabled by default so startup never pops a browser. Set `open_browser: true`
  in `config.yaml`, `--open-browser` (or `--open-browser false`), or
  `XIANYU_MCP_OPEN_BROWSER` to open a local setup page `/setup#token=...` once the
  server is ready (`XIANYU_MCP_NO_BROWSER=1` always suppresses it). The `/setup`
  page is public static HTML without any embedded token; the fragment token is
  read locally by page JavaScript to render the `mcpServers` config snippet and
  then cleared from the address bar. Also reachable at `/` for manual viewing.

## v0.2.6

### Fixed

- **Windows Terminal topology hand-off corrected**: previously we checked only
  `WindowsTerminal.exe` process existence and `WT_SESSION`, which caused
  self-creating tabs/windows whenever default-terminal delegation opened a new
  window for us, or leaving us in a non-WT conhost when no WT window existed.
  Now startup enumerates real visible top-level `CASCADIA_HOSTING_WINDOW_CLASS`
  windows and resolves our own console's host window via `GetConsoleWindow` +
  `GetWindow(GW_OWNER)` (polling until two consecutive reads agree, because
  pseudo-console ownership is briefly unset right when a WT tab starts):
  - If another pre-existing visible WT window exists, we activate that exact
    HWND (Alt keybd event + BringWindowToTop + SetForegroundWindow) and run
    `wt -w last new-tab` into it, then exit our original process — so a temporary
    delegation window closes and the server runs as a tab of the existing window.
  - If we are already inside a WT window tab and no other window exists, we run
    right there without duplicating a window or tab. Same safe fallback if
    `WT_SESSION` is set but our own host window cannot be identified.
  - Otherwise (not in WT and no visible WT window exists, even if a headless
    `WindowsTerminal.exe` background process exists), we run `wt -w new new-tab`
    to create a new Windows Terminal window and exit the original console.

## v0.2.5

### Changed

- **True single-exe, zero-touch config**: aligned startup and CLI behavior with
  `ego-bridge` (`clap` CLI supporting no-subcommand serve or `serve`,
  `--help`/`--version`, `--config` and flags for listen/token/ego URL/inbox/
  interval, `--rotate-token` with `--new-token`/`--rotate` aliases). The exe
  now **stays running** when `ego_mcp_token` is missing or ego-bridge is not up
  yet instead of exiting with code 1; `/healthz` reports `503` (`ego: "error"`)
  until connected and then recovers automatically without restarting.
- **ego-bridge credential & URL auto-discovery**: when `ego_mcp_token` is empty,
  finds a verified execute/admin token from a local ego-bridge `config.yaml`
  (plaintext `token` respecting `token_scope`) or legacy hex-encoded DPAPI
  `*.token.dpapi` files (decoded with `CryptUnprotectData`, UTF-16LE/UTF-8
  aware, SHA-256 verified against `tokens.json` `execute`/`admin` clients —
  readonly tokens are never used), and derives candidate `/mcp` URLs from
  bridge `listen` or `settings.json` plus default `127.0.0.1:8787`. Explicit env/
  CLI `ego_mcp_token` or `config.yaml` edits are picked up live without restart.
- **Config write-back with `yaml-edit`**: token updates preserve YAML comments
  and layout. Meta invocations (`--help`/`--version`/invalid subcommands) exit
  via `clap` before any WT hand-off or config write, and `--help`/`--version`
  are also excluded in the WT hand-off guard. Port bind failures now hint at an
  already-running instance.

## v0.2.4

### Fixed

- **Cross-platform CI**: gate the Windows-only `WindowsTerminal.exe` process
  name constant with `#[cfg(windows)]` so Linux `cargo clippy -D warnings`
  passes. Includes the Windows Terminal tab hand-off feature (same as the
  Windows build of v0.2.3).

## v0.2.3

### Added

- **Auto-attach to an existing Windows Terminal window**: on startup on
  Windows, if `xianyu-mcp.exe` is not already inside a WT tab and a
  `WindowsTerminal.exe` window was already running before this process started,
  it opens a new tab (`wt -w last new-tab`) in that window running the same exe
  and exits the old console. Only WT instances started before our process entry
  count, plus the child `--inside-wt-tab` marker and `WT_SESSION` checks prevent
  loops or false positives from WT started by/after this launch. Set
  `XIANYU_MCP_NO_WT_TAB=1` to opt out.

## v0.2.2

### Fixed

- **Truly standalone Windows exe**: link the MSVC C runtime statically
  (`crt-static`) so `xianyu-mcp.exe` runs on machines without the Visual C++
  Redistributable installed (`VCRUNTIME140.dll was not found` error fixed).

## v0.2.1

### Changed

- **Direct standalone exe on Releases**: the Release workflow now attaches
  `xianyu-mcp.exe` (with `xianyu-mcp.exe.sha256`) directly to the GitHub
  release alongside the zip bundle. Downloading the single exe is enough:
  first run creates a commented `config.yaml` with a random token next to the
  executable.

## v0.2.0

### Changed

- **Rewritten in Rust**: `xianyu-mcp` is now a native Rust (`tokio` + `axum` +
  `reqwest`) binary with no Node.js runtime or Node SEA blob embedded.
  Configuration, Streamable HTTP MCP sessions, tool schemas, error shapes,
  secret redaction and browser scripts remain compatible with v0.1.0.
- **Release size**: the standalone `xianyu-mcp.exe` is built directly with
  `cargo build --release` (`lto = "thin"`, stripped symbols), dramatically
  smaller than the Node SEA executable.

### Added

- **Rust test suite**: unit and integration coverage for config, search, item,
  SKU, chat, image downloads, inbox diff/polling/persistence, browser lane
  scheduling, ego-bridge MCP client reconnection, MCP tool contracts, HTTP
  sessions/SSE and the real compiled `xianyu-mcp.exe` binary.
- **Rust GitHub Actions**: CI runs `cargo fmt --check`, `cargo clippy -D warnings`
  and `cargo test --all-targets` on Ubuntu and Windows; the Release workflow
  builds and tests the Windows exe, publishes
  `xianyu-mcp-<tag>-win-x64.zip` and `.sha256`, and works with both `v*` tag
  pushes and manual `workflow_dispatch` runs.

## v0.1.0

### Added

- **HTTP MCP server for Xianyu**: search listings, read item details, SKUs and
  images, and read or send buyer-seller chat messages through a running
  `ego-bridge` instance (Streamable HTTP at `/mcp`, health check at `/healthz`).
- **Conversation watch inbox**: watch conversations in the background, poll for
  new seller messages, and expose them through `xianyu_wait_for_messages`,
  `xianyu_read_inbox` and `xianyu_ack_messages` backed by a local JSON file.
- **Seller communication rules**: server instructions and the
  `xianyu_send_chat_message` tool description require keeping negotiations to
  price and product facts and never disclosing or inventing the buyer's purpose.
- **Standalone Windows exe**: `xianyu-mcp.exe` is built from a single bundled
  script with Node.js single executable applications (esbuild + SEA blob
  injected into `node.exe`). No Node.js installation is needed to run it.
- **`config.yaml` next to the executable**: first run creates a fully commented
  template. An empty `token` is replaced with a random `xy_...` token and
  written back with all comments preserved; later starts reuse it. Environment
  variables override `config.yaml`; built-in defaults apply when a key is
  missing. `--rotate-token` (or `--new-token`) forces a new token and
  `XIANYU_MCP_CONFIG` selects another config file. Relative `inbox_path`
  values resolve against the directory containing `config.yaml`.
- **Startup summary**: prints the config path, listen address, MCP and health
  URLs, the bearer token and a ready-to-paste `mcpServers` snippet.
- **GitHub Actions**: CI typechecks and tests on Linux and Windows and builds
  the exe on Windows; pushing a `v*` tag publishes a Windows zip release with
  `xianyu-mcp.exe`, `start-xianyu-mcp.bat`, docs and a SHA-256 checksum.
