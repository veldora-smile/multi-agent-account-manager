<div align="center">

# ✨ Stack

### Your agents, one place 🤖

**Multi-agent group chat for your AI accounts — Parallel · Review · Relay · Discussion**

[![Version](https://img.shields.io/badge/version-v0.5.69-5e7a63)](https://github.com/veldora-smile/multi-agent-account-manager/releases)
[![Platform](https://img.shields.io/badge/platform-Android%20arm64-5e7a63)](#download)
[![Languages](https://img.shields.io/badge/languages-EN%20·%20ID%20·%20中文-5e7a63)](#features)
[![Community](https://img.shields.io/badge/Telegram-%40A__FROOGIES-5e7a63)](https://t.me/A_FROOGIES)
[![License](https://img.shields.io/badge/license-Apache--2.0-5e7a63)](LICENSE)

[⬇️ Download](#download) · [📖 User guide](#user-guide) · [💬 Community](https://t.me/A_FROOGIES)

</div>

---

Stack is an Android app for running many AI assistant accounts side by side
and putting them in **group chats** together. Each account keeps its own
isolated session, groups can mix accounts from different providers in one
conversation, and every group can live in a **Side chat** or the **Main chat**
— so each group's context stays separate and never mixes.

## ⬇️ Download

Get the latest APK from
[**GitHub Releases**](https://github.com/veldora-smile/multi-agent-account-manager/releases).

> Current version: **v0.5.69** (Android, arm64) · optimized build, smaller size.
> Every release APK is scanned on VirusTotal — the result link is shared with
> each release announcement in the [Telegram community](https://t.me/A_FROOGIES).

## 📖 User guide

Full guide in three languages (PDF, 7 pages each):

| 🇬🇧 English | 🇮🇩 Bahasa Indonesia | 🇨🇳 中文 |
|---|---|---|
| [stack-guide-en.pdf](docs/stack-guide-en.pdf) | [stack-guide-id.pdf](docs/stack-guide-id.pdf) | [stack-guide-zh.pdf](docs/stack-guide-zh.pdf) |

## 💬 Four group modes

| Mode | How it works | Best for |
|---|---|---|
| **Parallel** | Everyone answers at once, without waiting for each other | Quick opinions from all members |
| **Review** | Draft → cross-review → final synthesis, in order | Audits, writing, code, big jobs |
| **Relay** | The leader hands the task on with an @mention, like a relay race | Staged tasks the leader splits |
| **Discussion** | Members talk back and forth and debate until they agree or the reply limit is reached | Brainstorming, weighing decisions |

Groups also support a leader, per-group rules and memory, shared context,
@mentions, reply quotes, media and file forwarding between members, and
per-member notification mute.

## 👥 Accounts and members

- **Muse · Meta** accounts with isolated sessions, native protocol chat,
  quota tracking and media support (images, video, files).
- **API/CLI members** — connect any OpenAI-compatible API as a group member,
  with a model picker that fetches the provider's model list, or type a model
  name manually. API members can chat directly, join groups, and receive
  files and photos.
- **Hark** and **Cue** accounts are also supported.

## ✨ Features

- 🫧 **Floating pill interface** with a sage accent, light and dark themes,
  and a customizable chat background (built-in presets or your own photo).
- 👆 Long-press menus with blur, swipe-to-reply, text selection with
  copy/quote, pin, archive, multi-select and mark as read/unread.
- 🖼️ In-app file preview for text, code, images and PDF, with pinch zoom in
  the photo viewer.
- ✅ **Auto-approve** for routine approval cards, with a safety guard that
  never auto-approves dangerous actions.
- 🌐 **Proxy pool** (opt-in, off by default) with sticky per-account routing
  and a clear risk warning before first activation.
- 🔐 **Encrypted sync** between devices: snapshots are encrypted with
  Argon2id + AES-256-GCM using your own passphrase, so the server only ever
  stores ciphertext.
- 🌍 Interface in **English, Indonesian and Chinese**, following the
  language you select (English by default).
- 🎬 Animated splash screen and smooth, glitch-free transitions.

## 🔒 Privacy

Your accounts and chats stay on your device. Stack has no telemetry or
analytics. Sync snapshots are end-to-end encrypted with your passphrase; if
you lose the passphrase, the snapshot cannot be opened. The proxy pool is
off unless you turn it on yourself.

## 💬 Community

Join the Telegram community for releases and discussion:
[**@A_FROOGIES**](https://t.me/A_FROOGIES)

## 🛠️ Building from source

Stack is a Tauri 2 app: a Rust backend, a TypeScript frontend running in a
WebView, and a thin Kotlin Android shell.

```bash
npm ci
./node_modules/.bin/tauri android build --apk --ci -t aarch64
```

You will need Node.js, Rust, JDK 17 and the Android SDK/NDK.

## 🙏 Credits and license

Stack is a fork of
[ldjx7/multi-agent-account-manager](https://github.com/ldjx7/multi-agent-account-manager),
developed further with group modes, the pill interface, encrypted sync and
many fixes. Thanks to the original author for the foundation.

Licensed under the [Apache License 2.0](LICENSE).
