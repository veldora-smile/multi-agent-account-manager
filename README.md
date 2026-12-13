# Stack

**Your agents, one place.**

Stack is an Android app for running many AI assistant accounts side by side and
putting them in group chats together. Each account keeps its own isolated
session, and groups can mix accounts from different providers in one
conversation.

Current version: **v0.5.67** (Android, arm64)

## Download

Get the latest APK from
[GitHub Releases](https://github.com/veldora-smile/multi-agent-account-manager/releases).

Every release APK is also scanned on VirusTotal — the result link is shared
with each release announcement in the Telegram community below.

## Group chat modes

- **Parallel** — everyone answers at once; good for quick opinions from all members.
- **Review** — a leader splits the task, members cross-review each other's work,
  and the last member writes the final synthesis. Best for audits and big jobs.
- **Relay** — members take turns in a chain, handing over to the next member
  with an @mention until the chain closes.
- **Discussion** — members talk back and forth, reply to each other and debate
  until they agree or the reply limit is reached.

Groups also support a leader, per-group rules and memory, shared context,
@mentions, reply quotes, media and file forwarding between members, and
per-member notification mute.

## Accounts and members

- **Muse · Meta** accounts with isolated sessions, native protocol chat,
  quota tracking and media support (images, video, files).
- **API/CLI members** — connect any OpenAI-compatible API as a group member,
  with a model picker that fetches the provider's model list, or type a model
  name manually. API members can chat directly and join groups, and can
  receive files and photos.
- **Hark** and **Cue** accounts are also supported.

## Features

- Floating pill interface with a sage accent, light and dark themes, and a
  customizable chat background (built-in presets or your own photo).
- Long-press menus with blur, swipe-to-reply, text selection with copy/quote,
  pin, archive, multi-select and mark as read/unread.
- In-app file preview for text, code, images and PDF, with pinch zoom in the
  photo viewer.
- **Auto-approve** for routine approval cards, with a safety guard that never
  auto-approves dangerous actions.
- **Proxy pool** (opt-in, off by default) with sticky per-account routing and
  a clear risk warning before first activation.
- **Encrypted sync** between devices: snapshots are encrypted with
  Argon2id + AES-256-GCM using your own passphrase, so the server only ever
  stores ciphertext.
- Interface in **English, Indonesian and Chinese**, following the language
  you select.
- Animated splash screen and smooth, glitch-free transitions.

## Privacy

Your accounts and chats stay on your device. Stack has no telemetry.
Sync snapshots are end-to-end encrypted with your passphrase; if you lose the
passphrase, the snapshot cannot be opened. The proxy pool is off unless you
turn it on yourself.

## Community

Join the Telegram community for releases and discussion:
[@A_FROOGIES](https://t.me/A_FROOGIES)

## Building from source

Stack is a Tauri 2 app: a Rust backend, a TypeScript frontend running in a
WebView, and a thin Kotlin Android shell.

```bash
npm ci
./node_modules/.bin/tauri android build --apk --ci -t aarch64
```

You will need Node.js, Rust, JDK 17 and the Android SDK/NDK.

## Credits and license

Stack is a fork of
[ldjx7/multi-agent-account-manager](https://github.com/ldjx7/multi-agent-account-manager),
developed further with group modes, the pill interface, encrypted sync and
many fixes. Thanks to the original author for the foundation.

Licensed under the [Apache License 2.0](LICENSE).
