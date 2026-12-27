# Changelog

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
