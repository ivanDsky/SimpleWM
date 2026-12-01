# SimpleWM

A minimal, fast window manager for macOS: every display is split into three full-height slots, and your windows snap into them.

<p align="center">
  <img src="docs/slots.svg" alt="Three slots per display: left 1/4, middle 1/2, right 1/4" width="560">
</p>

SimpleWM is a tiny native binary written in Rust — no Electron, no Swift. It lives in the menu bar and has no Dock icon.

## Features

- **Three slots per display** — left 1/4, middle 1/2, right 1/4, each full height.
- **Keyboard first** — move the focused window one slot at a time, crossing to the next display at the edge, and move focus between neighbouring windows.
- **Drag to snap** — while dragging a window, a drop preview shows the target slot; release to snap. Preview styles: Glass, Outline, Solid. Optional haptic feedback.
- **New windows open instantly in the middle slot.**
- **Stacking** — when the target slot is occupied, windows stack; the focus shortcuts walk through the stack.
- **Fixed-size windows** (e.g. a Settings window) are centered in the slot instead of being stretched.
- **Glide animation** — display-synced, with speeds Off, Brisk, Snappy (default), Smooth and Ultra slow. Respects Reduce Motion.
- **Window spacing** between windows and around screen edges, adjustable in Settings → General (default 2 pt).
- **Multi-display aware.**
- **Launch at login.**

## Install

Paste this into Terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/ivanDsky/SimpleWM/main/scripts/install.sh | bash
```

The [script](scripts/install.sh) downloads the latest build, installs **SimpleWM.app** into `/Applications` (or `~/Applications` if `/Applications` isn't writable) and opens it. Run the same command again to update. Set `SIMPLEWM_INSTALL_DIR` to install somewhere else.

When asked, turn on SimpleWM in System Settings → Privacy & Security → **Accessibility**.

> SimpleWM is ad-hoc signed, not notarized. Installing with `curl` doesn't mark the app as downloaded from the internet, so Gatekeeper doesn't block it. Each update has a new signature, so macOS asks for Accessibility again after updating.

Requires macOS 13 or later. The build is universal (Apple Silicon and Intel).

## Usage

| Shortcut | Action |
| --- | --- |
| <kbd>⌃</kbd> <kbd>←</kbd> / <kbd>⌃</kbd> <kbd>→</kbd> | Move the focused window one slot left / right (crosses to the next display at the edge) |
| <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>←</kbd> / <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>→</kbd> | Move focus to the neighbouring window |

You can also drag any window: the drop preview shows the slot it will land in, and releasing the mouse snaps it there.

### Mission Control conflict

macOS's Mission Control uses <kbd>⌃</kbd><kbd>←</kbd> / <kbd>⌃</kbd><kbd>→</kbd> ("Move left/right a space") by default. SimpleWM detects the conflict and offers a one-click switch to turn those system shortcuts off.

## Settings

Open Settings from the menu-bar icon.

- **Shortcuts**: all four shortcuts are configurable. Click a shortcut and press the new keys (use ⌃, ⌥ or ⌘, or an F-key; Esc cancels). The **↺** button restores the default.
- **General**: window spacing (0–24 pt), launch at login, and status.
- **Animation**: glide speed, drop-preview style, haptic feedback.

## Build from source

You need a Rust toolchain (edition 2024) on macOS.

```sh
cargo build --release          # binary at target/release/simplewm
scripts/bundle-macos.sh        # dist/SimpleWM.app and dist/SimpleWM-macos.zip for this machine's architecture
scripts/bundle-macos.sh --universal   # arm64 + x86_64 (needs both rustup targets)
```

The bundle script ad-hoc signs the app.

To publish a new build for the install script, push a `v*` tag or run the **Publish install build** workflow. It replaces `SimpleWM-macos.zip` on the `latest` release; there are no versioned releases.

## Roadmap

- Windows backend (the macOS code lives in `src/macos/`; a Windows implementation is planned).

## License

[MIT](LICENSE) © 2026 ivanDsky
