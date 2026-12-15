# OpenCode Go Desktop

A standalone, native desktop chat client for **OpenCode Go**, built with **Tauri 2**, **React 19**, **TypeScript** and **Rust**.

It is a regular API client for the documented Go inference endpoint — it does not impersonate the official OpenCode app, does not replay agent payloads, and does not use free-tier chat models.

## Features

- **Streaming chat** over `POST https://opencode.ai/inference/go/openai/v1/chat/completions` with incremental SSE rendering
- **Markdown responses** (GFM tables, task lists, code blocks) with no raw HTML
- **Model picker** populated from `GET https://opencode.ai/inference/go/v1/models`, with a built-in fallback list
- **Usage meters** (5-hour rolling, weekly, monthly) from `GET https://opencode.ai/inference/go/v1/usage`
- **OS keychain storage** for the API key via the Rust `keyring` crate — the key is never returned to the webview; only the Rust backend reads it for requests
- **Stable per-conversation session IDs** (`ses_` + 32 hex chars) sent as `x-opencode-session` on every chat request
- **Stop generation** with immediate cancellation in the Rust backend, keeping partial output
- **Local conversations** persisted in `localStorage` with defensive migration/sanitization
- **System-browser links** for the console, docs and Markdown links, opened through a Rust command that only accepts `https://opencode.ai` URLs
- **Friendly errors** for `401` invalid key, `403` missing Go subscription, `429` usage limit (with `Retry-After`), `5xx`, timeouts and network failures
- **Dark, responsive UI** with model selector, conversation list, retry, copy, keyboard shortcuts and accessible dialogs

## Requirements

- [OpenCode Go](https://opencode.ai/console/go) subscription (Go, Go Plus or Go Teams) and a workspace API key (`oc_sk_...`)
- [Node.js](https://nodejs.org/) 22.12+ or 20.19+ (Vite 8 requirement) and npm
- [Rust](https://www.rust-lang.org/tools/install) 1.92+ (stable; see `src-tauri/Cargo.toml`)
- [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS (WebView2 on Windows, WebKitGTK on Linux, Xcode CLT on macOS)

> **OpenCode Go is required.** Free-tier chat models on OpenCode are restricted to the official OpenCode clients and are not used by this app. A key without an active Go subscription will receive a clear `403` message from the API and in the UI.

## Getting started

```bash
npm install
npm run tauri dev
```

On first launch, open **Settings** (gear icon or "Add API key"), paste your workspace API key and save it. The key is stored in your OS keychain and only read by the Rust backend when making requests.

### Build a release bundle

```bash
npm run tauri build
```

Installers are written to `src-tauri/target/release/bundle/`.

### Browser-only preview

`npm run dev` serves the React UI in a browser with a notice banner; keychain and API calls are disabled outside Tauri and the app will not crash.

## Testing

```bash
npm test                                         # Vitest frontend unit tests
npm run build                                    # TypeScript + Vite production build
cargo test --manifest-path src-tauri/Cargo.toml  # Rust unit tests
cargo check --manifest-path src-tauri/Cargo.toml # Rust type/build check
```

CI runs the frontend job on Ubuntu (Node 22) and the Rust job on Windows (stable Rust); both require no API key.

## How it works

| Layer | Responsibility |
| --- | --- |
| React (`src/`) | Chat UI, conversation store in `localStorage` (`opencode-go-desktop:v1`), model/usage display, Markdown rendering |
| Tauri commands (`src-tauri/src/`) | Keychain access, HTTP calls to OpenCode Go, SSE parsing, cancellation registry, timeouts |
| OpenCode Go API | `https://opencode.ai/inference/go` — models, usage and chat completions |

### API boundary and security

- **Go endpoint only.** Chat requests go to `https://opencode.ai/inference/go/openai/v1/chat/completions`. The free/non-Go inference endpoints are never called.
- **Honest identification.** Requests send `User-Agent: opencode-go-desktop/<version>` — the app identifies itself rather than spoofing the official OpenCode client.
- **Stable sessions.** Each conversation gets a `ses_<32 hex>` session ID (generated with `crypto.getRandomValues`) that is validated in Rust and sent as `x-opencode-session` on every chat turn.
- **Key handling.** `save_api_key` validates the `oc_sk_` prefix, trims the value and writes it to the OS keychain (`keyring`). Chat, models and usage commands load the key inside Rust; it is never returned to JavaScript, placed in `localStorage`, or logged. Error messages are designed not to echo credentials.
- **Streaming.** The Rust backend uses a streaming HTTP client with connect/request timeouts, parses SSE incrementally across arbitrary chunk boundaries (including CRLF, comments and multi-line `data:` fields), emits `delta` / `reasoning` / `done` / `error` events over a Tauri `Channel`, and stops promptly on `[DONE]`, end of stream or cancellation.
- **Cancellation.** Active requests are registered by `request_id`; `cancel_chat` cancels the token and stops the stream promptly, keeping any partial output already received.
- **External links.** `open_external_url` accepts only `https://opencode.ai` (and subdomains) without embedded credentials and opens the URL in the OS default browser. The webview never navigates to remote pages.
- **CSP.** The Tauri webview only loads bundled assets and can only connect to Tauri IPC; remote scripts are not executed.

## Project structure

```
src/                  React + TypeScript frontend
  components/         ChatPane, Composer, ExternalLink, Sidebar, SettingsModal, Markdown, Icons
  lib/                API wrapper, storage, models, formatting, session IDs, types
  lib/frontend.test.ts
src-tauri/            Rust backend (Tauri 2)
  src/                Commands, keychain, HTTP/SSE client, error mapping, unit tests
  icons/              App icons
  tauri.conf.json
.github/workflows/ci.yml
```

## Limitations

- **Live end-to-end verification requires an active OpenCode Go subscription.** The automated tests use fixtures and unit tests for SSE parsing, request validation, error mapping and storage; they do not call the real Go API. The development account used for this build had no active Go subscription (the API returns `403`), so live chat was not exercised end-to-end.
- Model IDs in the built-in fallback list are best-effort; the live list from `/v1/models` replaces them whenever it is available.
- Usage meter labels follow the Go API's `rolling`, `weekly` and `monthly` buckets; exact bucket names may evolve.
- Conversations are stored unencrypted in the webview's local storage on your machine; the API key is not part of that store.
- Attachments, tool calls, multi-modal input and system-prompt editing are not implemented yet.

## License

MIT
