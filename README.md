# Case Studio

**Privacy-first local LLM desktop studio, daemon, and CLI** powered by `llama.cpp` — with OpenAI (`/v1/*`) and Ollama (`/api/*`) API compatibility and a true **1-click zero-internet Offline Mode**.

![Case Studio — Local LLM Desktop Workspace](docs/chat-studio.png)

---

## Download & Install (No Rust, Node.js, or C++ Required)

End users do **not** need to install Rust, Node.js, or any build tools. Download the prebuilt installer from **[GitHub Releases](https://github.com/abdurraafay90/CASE-Studio/releases/latest)**:

| Platform | Recommended 1-Click Installer | Other Formats |
|---|---|---|
| **Windows (x64)** | `Case_*_x64-setup.exe` | `.msi` installer, `case-windows-x64.exe` (CLI) |
| **macOS (Apple Silicon)** | `Case_*.dmg` | `case-macos-arm64` (CLI) |
| **Linux (x64)** | `Case_*.AppImage` | `.deb`, `case-linux-x64` (CLI) |

> **Windows SmartScreen note**: Because open-source builds are unsigned, Windows may show *"Windows protected your PC"* on first launch. Click **More info → Run anyway** to proceed.

---

## Why Case Studio Was Built (Zero Data Logging & Offline Mode)

Case Studio was created in response to reports and privacy concerns around **data logging, telemetry, and server-side storage** in existing local LLM tools such as **Ollama** and **LM Studio**. Running models locally should mean your prompts, chats, and local files **never** leave your machine.

What Case Studio guarantees:

- **Zero Telemetry & Zero Analytics**: No usage tracking, no crash reporters, no analytics beacons, and no external Google Fonts/CDN calls on launch.
- **1-Click Zero-Internet Kill Switch (`Offline · Zero Net`)**:
  - Toggle **Online / Offline · Zero Net** directly in the top titlebar or in **Settings → Privacy & Offline Mode (Zero Internet Access)**.
  - Turning Offline Mode **on** immediately cuts off *all* outbound network connections from the app (Hugging Face searches, model pulls, engine downloads/updates, and remote `http(s)://` image URLs).
  - If you enable Offline Mode **mid-download**, active transfers are safely paused (preserving `.part` progress on disk) and a popup explains how to resume later.
  - If you try to search or download while Offline Mode is enabled, Case pops up a notice with a direct **`Open Offline Settings`** button to jump straight to the toggle (or turn internet access back on in one click).
  - Local chat, installed `.gguf` models, Modelfile presets, and local `/v1/*` + `/api/*` API endpoints continue working 100% offline.
- **Hardened Local Security**:
  - Local `config.json`, SQLite chat history, and `.gguf` weights stay strictly on your machine.
  - Hugging Face tokens (`hf_token`) are write-only in the HTTP API (`null` on `GET`/`PATCH /internal/settings`).
  - Mutating `/internal/*` routes enforce strict `Origin` + `application/json` CSRF checks, and binding non-loopback addresses (`0.0.0.0`, LAN IPs) is refused unless `CASE_API_KEY` authentication is set.

![Case Studio — Privacy & Offline Mode (Zero Internet Access)](docs/offline-mode.png)

---

## First-Run Quick Start

1. **Install & Launch** Case Studio from [Releases](https://github.com/abdurraafay90/CASE-Studio/releases/latest).
2. **Install Inference Engine**: Click **Install Engine** in the banner once to fetch the hardware-matched `llama-server` binary (Vulkan / CUDA / Metal / CPU). *(Skip if you already brought your own engine or stay offline after setup.)*
3. **Add a Model**:
   - **Download**: Open **Model Search** to browse curated models or search Hugging Face GGUF repositories with hardware RAM/VRAM fit estimates.
   - **Import Offline**: Open **Library → Import** to register an existing local `.gguf` (plus optional `mmproj` for vision) directly from disk.
4. **Go Air-Gapped (Optional)**: Click **`Online`** in the titlebar to switch to **`Offline · Zero Net`** whenever you want guaranteed zero internet access.

---

## Key Features

- **Desktop Studio UI**: Built with Tauri 2, React, TypeScript, and Tailwind CSS — streaming chat, collapsible `<think>` / reasoning blocks, right-hand parameter & system-prompt inspector, `Ctrl+K` command palette, Dark & Light themes, and system tray support.
- **OpenAI & Ollama Drop-In APIs**:
  - OpenAI-compatible: `GET /v1/models`, `POST /v1/chat/completions`, `POST /v1/embeddings`
  - Ollama-compatible: `GET /api/version`, `GET /api/tags`, `GET /api/ps`, `POST /api/show`, `POST /api/chat`, `POST /api/generate`, `POST /api/embed`, `POST /api/create`, `POST /api/pull`, `DELETE /api/delete`
- **Standalone CLI & Daemon (`case`)**: Interactive REPL, single-shot prompts, model management, Modelfile presets, and headless daemon mode on `http://127.0.0.1:11435` (coexists cleanly beside Ollama's `11434`).
- **Automatic Hardware Tuning**: Detects RAM, AVX2, CUDA, Vulkan, and Metal; falls back from GPU to CPU automatically if VRAM is exceeded; manages idle keep-alive unloading and Windows Job Object child cleanup.

---

## API & CLI Usage

### OpenAI-Compatible Endpoint
```bash
curl http://127.0.0.1:11435/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d '{
    "model": "qwen3:4b",
    "messages": [{ "role": "user", "content": "Hello!" }],
    "stream": true
  }'
```

### Ollama-Compatible Endpoint
```bash
curl http://127.0.0.1:11435/api/chat \
  -d '{
    "model": "qwen3:4b",
    "messages": [{ "role": "user", "content": "Hello!" }]
  }'
```

### CLI Examples
```bash
case serve                            # Start headless daemon on 127.0.0.1:11435
case list                             # List installed models & presets
case run qwen3:4b "Explain Rust RAII" # Single-shot inference (or omit prompt for REPL)
case import ./model.gguf --copy       # Import a local GGUF file
case create my-coder:latest -f Modelfile
```

To expose the daemon beyond localhost (e.g. on your LAN), set `CASE_API_KEY`:
```bash
CASE_API_KEY="your-secret-token" case serve --host 0.0.0.0 --port 11435
```

---

## Building from Source (Developers)

### Prerequisites
- [Rust](https://rustup.rs/) (stable)
- [Node.js](https://nodejs.org/) (v20+)
- Platform Tauri prerequisites (WebView2 on Windows, Xcode CLT on macOS, `libwebkit2gtk-4.1-dev` on Ubuntu)

### Development & Build Commands
*(On Windows PowerShell where `npm.ps1` execution may be restricted, use `npm.cmd`.)*

```bash
# Install desktop frontend dependencies
npm.cmd --prefix apps/desktop install

# Run full Tauri desktop app in dev mode
npm.cmd --prefix apps/desktop run tauri dev

# Build production desktop executable & OS installers (.exe / .msi / .dmg / .AppImage)
npm.cmd --prefix apps/desktop run tauri build

# Build standalone CLI + daemon binary
cargo build --release -p case-cli

# Run tests, strict lints, and frontend checks
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
npm.cmd --prefix apps/desktop run typecheck
npm.cmd --prefix apps/desktop run build
```

### Workspace Structure
- `apps/desktop` — Tauri 2 + React + TypeScript desktop application
- `crates/case-core` — Config, SQLite DB, hardware probe, GGUF/Modelfile parsers, Hugging Face Hub client, resumable downloader, and `llama-server` supervisor/installer
- `crates/case-server` — Axum HTTP server (`/v1/*`, `/api/*`, `/internal/*`) with CORS, CSRF guard, Offline Mode enforcement, and optional `CASE_API_KEY` auth
- `crates/case-cli` — `case` CLI & interactive REPL

---

## License

[MIT](LICENSE) © 2026 Case Contributors
