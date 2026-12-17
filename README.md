# Equicord Installer

An unofficial Windows app that installs and updates [Equicord for Discord Phoenix](https://github.com/Equicord/Equicord-2) (the `dev` branch of Equicord-2). Its look is modeled on Equicord's official installer, [Equilotl](https://github.com/Equicord/Equilotl).

> **Unofficial.** This app isn't made, endorsed or supported by the Equicord developers. It installs Equicord's automatic **devbuild** for Discord Phoenix, which is a pre-release.

## Download

Get `Equicord-Installer.zip` from the [Releases](../../releases) page, extract it, and run `Equicord-Installer.exe`. Windows may show "Windows protected your PC" because the app isn't signed: click **More info → Run anyway**. It's a single standalone `.exe` for Windows 10 and 11.

**VirusTotal:** the v2.1.0 download was scanned by 66 security vendors and none flagged it ([0/66 report](https://www.virustotal.com/gui/file/7497c240e2a3b0f2039f613fdfdf306c9f7bbfd62ddc6418f7049ecf8347959e)).

## What it does

- **Install**: downloads Equicord's ready-made [devbuild](https://github.com/Equicord/Equicord-2/releases/tag/devbuild) for Discord Phoenix (about 33 MB), checks it against the SHA-256 checksum GitHub publishes, closes Discord Phoenix if it's open, and installs Equicord into it. It takes seconds, and no build tools are needed.
- **Update checks**: checks GitHub when it starts and every hour. When Equicord publishes a new devbuild, a popup lists what changed and asks whether to update now or later.
- **Discord updates**: Discord Phoenix can remove Equicord when it updates itself. The app notices and offers to install it again.
- **Reinstall / Repair**: downloads a fresh copy of the devbuild and reinstalls it.
- **Uninstall**: removes Equicord from Discord Phoenix.
- **Tray**: with automatic update checks on, closing the window keeps the app in the system tray. "Start with Windows" launches it there at sign-in.
- **Opening animation**: the icon spins in, the name shows for a moment, then it settles into the header (click to skip).

It finds Discord Phoenix the same way Equicord's injector does. An old standalone install in `%LOCALAPPDATA%\DiscordPhoenix\app` that's missing `discord-packaging.json` is skipped in favor of the launcher install in `%LOCALAPPDATA%\Discord\phoenix-*`. The download lives in `%LOCALAPPDATA%\EquicordManager\devbuild`, and errors are logged to `%LOCALAPPDATA%\EquicordManager\crash.log`.

## Upgrading from 2.0.x or earlier

Older versions built Equicord from source on your PC. Since 2.1.0 the app downloads the ready-made devbuild instead, so the old build folder, `%LOCALAPPDATA%\EquicordManager\Equicord-2`, is **no longer used**. You can delete it to free up several GB of storage. Your settings and installed version carry over.

## Custom icon

Put an `icon.png` next to the exe and the app uses it for its window, header and tray icon.

## Building

Written in Rust with [egui](https://github.com/emilk/egui) (`eframe`) and [tray-icon](https://github.com/tauri-apps/tray-icon).

On Windows: `cargo build --release`. The exe is at `target\release\equicord-installer.exe`.

Cross-compiling from Linux: `cargo build --release --target x86_64-pc-windows-gnu` with the MinGW-w64 toolchain installed. `EQI_ICON_PNG` and `EQI_ICON` (an `.ico`) override the built-in app icon and exe icon.

## Third-party code

`assets/equicord-inject.exe` is Equicord's installer tool, built unmodified from [Equicord-2](https://github.com/Equicord/Equicord-2) (commit `7d67960`, the same commit as the current devbuild) and shipped inside the app to install the downloaded `equicord.dll`. It's licensed under the GNU GPL v3.0 (`assets/equicord-inject-LICENSE.txt`); its source is in the Equicord-2 repository (`crates/equicord-inject`).

## Credits

- [Equicord](https://github.com/Equicord) for Equicord and Equilotl, whose visual style this app follows.
- [Inter](https://rsms.me/inter/) font by Rasmus Andersson, under the SIL Open Font License (`assets/Inter-LICENSE.txt`).
