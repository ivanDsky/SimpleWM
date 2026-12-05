# SimpleWM

A minimal, fast window manager for macOS and Windows: every display is split into three full-height slots, and your windows snap into them.

<p align="center">
  <img src="docs/slots.svg" alt="Three slots per display: left 1/4, middle 1/2, right 1/4" width="560">
</p>

SimpleWM is a tiny native binary written in Rust — no Electron, no Swift, no .NET. On macOS it lives in the menu bar and has no Dock icon; on Windows it lives in the notification area.

## Features

- **Three slots per display** — left 1/4, middle 1/2, right 1/4, each full height.
- **Keyboard first** — move the focused window one slot at a time, crossing to the next display at the edge; move focus to the neighbouring slot, or through the windows stacked in the current one. After a focus shortcut, an accent ring briefly outlines the newly focused window (can be turned off).
- **Drag to snap** — while dragging a window, a drop preview shows the target slot; release to snap. Preview styles: Glass, Outline, Solid. Optional haptic feedback.
- **New windows open instantly in the middle slot.**
- **Stacking** — when the target slot is occupied, windows stack. Focus left/right lands on the stack's front window and leaves its order alone; focus up/down walks through the stack.
- **Fixed-size windows** (e.g. a Settings window) are centered in the slot instead of being stretched.
- **Glide animation** — display-synced, with speeds Off, Brisk, Snappy (default), Smooth and Ultra slow. Respects Reduce Motion (macOS) and "Animation effects" (Windows).
- **Window spacing** between windows and around screen edges, adjustable in Settings → General (default 2 pt; on Windows it scales with the display's DPI).
- **Hide title bars** (Windows, off by default) — snapped windows keep their title bar just above the screen, so the content fills the slot. A fixed-size window too tall for the screen, such as a game in windowed mode, covers the whole display instead of being cut off at the bottom. Apps that draw their own title bar (browsers, Terminal) are unchanged. A window whose title bar is hidden closes with Alt+F4 or its Alt+Space menu. With a monitor above, the title bar shows on that monitor.
- **Multi-display aware.**
- **Launch at login.**

## Install on macOS

Paste this into Terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/ivanDsky/SimpleWM/main/scripts/install.sh | bash
```

The [script](scripts/install.sh) downloads the latest build, installs **SimpleWM.app** into `/Applications` (or `~/Applications` if `/Applications` isn't writable) and opens it. Run the same command again to update. Set `SIMPLEWM_INSTALL_DIR` to install somewhere else.

When asked, turn on SimpleWM in System Settings → Privacy & Security → **Accessibility**.

> SimpleWM is ad-hoc signed, not notarized. Installing with `curl` doesn't mark the app as downloaded from the internet, so Gatekeeper doesn't block it. Each update has a new signature, so macOS asks for Accessibility again after updating.

Requires macOS 13 or later. The build is universal (Apple Silicon and Intel).

## Install on Windows

Paste this into PowerShell (no administrator rights needed):

```powershell
irm https://raw.githubusercontent.com/ivanDsky/SimpleWM/main/scripts/install.ps1 | iex
```

The [script](scripts/install.ps1) downloads the latest build, installs **SimpleWM.exe** into `%LOCALAPPDATA%\Programs\SimpleWM`, adds a Start menu shortcut and starts it. The first time, Settings opens. Run the same command again to update. Set `SIMPLEWM_INSTALL_DIR` to install somewhere else.

Requires 64-bit Windows 10 or 11 (x64).

> SimpleWM isn't code-signed. Installing from PowerShell doesn't mark the file as downloaded, so SmartScreen doesn't block it. Windows doesn't let a normal app move windows of apps running as administrator; run SimpleWM as administrator if you need that.

To uninstall: quit SimpleWM from its notification-area icon, turn off **Launch at login** first if it's on (or delete the `SimpleWM` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`), then delete `%LOCALAPPDATA%\Programs\SimpleWM`, the **SimpleWM** Start menu shortcut and the registry key `HKCU\Software\SimpleWM`.

## Usage

| macOS | Windows | Action |
| --- | --- | --- |
| <kbd>⌃</kbd> <kbd>←</kbd> / <kbd>⌃</kbd> <kbd>→</kbd> | <kbd>Win</kbd> <kbd>←</kbd> / <kbd>Win</kbd> <kbd>→</kbd> | Move the focused window one slot left / right (crosses to the next display at the edge) |
| <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>←</kbd> / <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>→</kbd> | <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>←</kbd> / <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>→</kbd> | Focus the front window in the neighbouring slot (across displays). In the leftmost / rightmost slot, step through its stack instead |
| <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>↑</kbd> / <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>↓</kbd> | <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>↑</kbd> / <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>↓</kbd> | Focus the previous / next window stacked in the current slot (wraps around) |
| <kbd>⌃</kbd> <kbd>⌥</kbd> <kbd>S</kbd> | <kbd>Win</kbd> <kbd>Alt</kbd> <kbd>S</kbd> | Open Settings |

You can also drag any window: the drop preview shows the slot it will land in, and releasing the mouse snaps it there.

On Windows, SimpleWM's shortcuts take over the system's own <kbd>Win</kbd> <kbd>←</kbd> / <kbd>→</kbd> (Snap), <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>←</kbd> / <kbd>→</kbd> (move to the other monitor) and <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>↑</kbd> / <kbd>↓</kbd> (stretch to full height) while it runs.

### Mission Control conflict (macOS)

macOS's Mission Control uses <kbd>⌃</kbd><kbd>←</kbd> / <kbd>⌃</kbd><kbd>→</kbd> ("Move left/right a space") by default, and the <kbd>⌃</kbd><kbd>⇧</kbd> arrow keys for slow-motion variants of those, Mission Control and Application windows. SimpleWM detects the conflict and offers a one-click switch to turn off the ones its shortcuts use; plain <kbd>⌃</kbd><kbd>↑</kbd> / <kbd>⌃</kbd><kbd>↓</kbd> keep working.

### Snap conflict (Windows)

With Windows Snap on (Settings → System → Multitasking → **Snap windows**), dragging a window to a screen edge also triggers Snap and its layouts. SimpleWM detects this and offers a **Turn off for me** button on the Shortcuts tab of its Settings, plus a link to the Windows setting to turn it back on.

## Settings

Open Settings with <kbd>⌃</kbd> <kbd>⌥</kbd> <kbd>S</kbd> (macOS) or <kbd>Win</kbd> <kbd>Alt</kbd> <kbd>S</kbd> (Windows), from the menu-bar icon (macOS), or by clicking the notification-area icon (Windows; right-click for Quit). On Windows, starting SimpleWM again while it runs also opens Settings.

- **Shortcuts**: all seven shortcuts are configurable. Click a shortcut and press the new keys (use ⌃, ⌥ or ⌘, or an F-key on macOS; Win, Ctrl or Alt, or an F-key on Windows; Esc cancels). The **↺** button restores the default.
- **General**: window spacing (0–24 pt), hide title bars (Windows), launch at login, and status.
- **Animation**: glide speed, drop-preview style, focus highlight, haptic feedback (macOS).

## Build from source

You need a Rust toolchain (edition 2024).

```sh
cargo build --release          # binary at target/release/simplewm (simplewm.exe on Windows)
scripts/bundle-macos.sh        # macOS: dist/SimpleWM.app and dist/SimpleWM-macos.zip for this machine's architecture
scripts/bundle-macos.sh --universal   # macOS: arm64 + x86_64 (needs both rustup targets)
```

The bundle script ad-hoc signs the app. On Windows, `build.rs` embeds the icon and manifest from `packaging/windows/`. From a Mac you can check the Windows code with `cargo check --target x86_64-pc-windows-msvc`.

Platform code lives in `src/macos/` and `src/windows/`; the slot geometry, animation curve, shortcuts and preferences in `src/` are shared.

To publish new builds for the install scripts, push a `v*` tag or run the **Publish install build** workflow. It replaces `SimpleWM-macos.zip` and `SimpleWM-windows.zip` on the `latest` release; there are no versioned releases.

## License

[MIT](LICENSE) © 2026 ivanDsky
