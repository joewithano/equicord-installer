# Equicord Installer

An unofficial Windows app that installs and updates [Equicord for Discord Phoenix](https://github.com/Equicord/Equicord-2) (the `dev` branch of Equicord-2). Its look is modeled on Equicord's official installer, [Equilotl](https://github.com/Equicord/Equilotl).

> **Unofficial.** This app isn't made, endorsed or supported by the Equicord developers. Equicord-2 has no releases yet, so this app builds it from source on your PC.

## Download

Get `Equicord-Installer.exe` from the [Releases](../../releases) page and run it. Windows may show "Windows protected your PC" because the app isn't signed: click **More info → Run anyway**. It's a single standalone `.exe` for Windows 10 and 11.

## What it does

- **Install**: checks for the build tools Equicord needs (Git, Rust, just, Node.js 22.18+, pnpm, Visual Studio C++ Build Tools) and offers to install any that are missing with winget. Then it downloads Equicord-2, updates Rust, builds it (`just setup`, `just build`), closes Discord Phoenix if it's open, and installs Equicord into it.
- **Update checks**: checks GitHub when it starts and every hour. When there's a new commit on `dev`, a popup lists what changed and asks whether to update now or later.
- **Discord updates**: Discord Phoenix can remove Equicord when it updates itself. The app notices and offers to install it again.
- **Reinstall / Repair**: fetches the latest source, rebuilds everything, and reinstalls.
- **Uninstall**: removes Equicord from Discord Phoenix.
- **Tray**: with automatic update checks on, closing the window keeps the app in the system tray. "Start with Windows" launches it there at sign-in.
- **Opening animation**: the icon spins in, the name shows for a moment, then it settles into the header (click to skip).

It finds Discord Phoenix the same way Equicord's injector does. An old standalone install in `%LOCALAPPDATA%\DiscordPhoenix\app` that's missing `discord-packaging.json` is skipped in favor of the launcher install in `%LOCALAPPDATA%\Discord\phoenix-*`. Equicord's source and build live in `%LOCALAPPDATA%\EquicordManager`, and errors are logged to `crash.log` there.

## Custom icon

Put an `icon.png` next to the exe and the app uses it for its window, header and tray icon.

## Building

Written in Rust with [egui](https://github.com/emilk/egui) (`eframe`) and [tray-icon](https://github.com/tauri-apps/tray-icon).

On Windows: `cargo build --release`. The exe is at `target\release\equicord-installer.exe`.

Cross-compiling from Linux: `cargo build --release --target x86_64-pc-windows-gnu` with the MinGW-w64 toolchain installed. `EQI_ICON_PNG` and `EQI_ICON` (an `.ico`) override the built-in app icon and exe icon.

## Credits

- [Equicord](https://github.com/Equicord) for Equicord and Equilotl, whose visual style this app follows.
- [Inter](https://rsms.me/inter/) font by Rasmus Andersson, under the SIL Open Font License (`assets/Inter-LICENSE.txt`).
