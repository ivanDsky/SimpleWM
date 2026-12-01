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

1. Download `SimpleWM-<version>.dmg` (or the `.zip`) from the [Releases](../../releases) page.
2. Open the DMG and drag **SimpleWM** to **Applications**.
3. SimpleWM is ad-hoc signed and not notarized, so Gatekeeper will complain on first launch. Either right-click the app → **Open**, or run:

   ```sh
   xattr -dr com.apple.quarantine /Applications/SimpleWM.app
   ```

4. Launch it and grant **Accessibility** access in System Settings → Privacy & Security → Accessibility.

> After every update macOS asks for Accessibility access again, because the ad-hoc signature changes with each build.

Requires macOS 13 or later. Releases are universal (Apple Silicon and Intel).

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
scripts/bundle-macos.sh        # dist/SimpleWM.app, .zip and .dmg for this machine's architecture
scripts/bundle-macos.sh --universal   # arm64 + x86_64 (needs both rustup targets)
```

The bundle script ad-hoc signs the app and produces `dist/SimpleWM-<version>-macos.zip` and `dist/SimpleWM-<version>.dmg`.

To cut a release, bump `version` in `Cargo.toml`, then push a matching tag (`v<version>`); GitHub Actions builds and publishes it.

## Roadmap

- Windows backend (the macOS code lives in `src/macos/`; a Windows implementation is planned).

## License

[MIT](LICENSE) © 2026 ivanDsky
