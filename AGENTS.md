# AGENTS.md — Multi-Agent & Multi-Device Collaboration Guide

This file provides shared context, architectural invariants, and coordination rules for AI agents and human contributors working on **LobotomyOS** across multiple devices. Keep `README.md` focused on end-user documentation; keep engineering/agent coordination details here.

---

## 1. Project Mission & Hard Boundaries

**LobotomyOS** is a legal, open-source (MIT) Windows 11 deployment kit builder written in **Rust** (`eframe`/`egui`). It generates `autounattend.xml`, `console-setup.ps1`, and pure-Rust ISO 9660 + Joliet `kit.iso` images to turn a clean, official Windows 11 installation into a dedicated gaming console.

**Non-negotiable rules (never violate these):**
- **No Windows ISO bundling or modification:** Never include, download, patch, or redistribute Windows binaries/ISOs.
- **No activation or cracking tools:** Never add KMS/HWID/activation scripts or license bypasses.
- **Preserve core gaming & OS integrity:** Debloat logic must **never** break Microsoft Store, App Installer (`winget`), Xbox Identity / Gaming Services, or kernel-level Anti-Cheat dependencies (e.g., Defender core, VBS/TPM drivers, Windows Update core).
- **No black-screen bricks:** Shell replacement in `Winlogon\Shell` must always verify the target launcher executable exists before overwriting `explorer.exe`, and always emit `C:\LobotomyOS\restore-desktop.ps1` (and `apply-shell.ps1` when the executable is not yet present), each with a self-elevating `.cmd` wrapper that runs it with `-ExecutionPolicy Bypass` (Windows 11's default `Restricted` policy blocks the `.ps1` files on their own).

---

## 2. Architecture & Module Contracts

| File | Responsibility | Key Contracts |
| --- | --- | --- |
| `src/lib.rs` | Core library exports & metadata | Re-exports all core modules (`config`, `xml_generator`, `ps_generator`, `drive_utils`, `iso_builder`, `preset`, `usb_flasher`) for both the GUI binary and integration tests. |
| `src/config.rs` | `LobotomyConfig`, `ConsoleLauncher` enum, input validation | All user inputs must pass `validate_config()` before generation. Enforces Windows username limits (1–20 chars, disallowed chars, reserved names), rejects control characters in usernames/passwords/custom paths/args, and validates custom launcher `.exe` paths. Input locales come in two flavors: `effective_input_locale()` (installed system; Microsoft's default IME profiles for ja-JP/ko-KR/zh-CN) and `effective_winpe_input_locale()` (keyboard layout only, for Windows Setup). |
| `src/xml_generator.rs` | Generates `autounattend.xml` | Uses `quick-xml` `Writer` (automatic XML escaping, explicit non-self-closing `<Value></Value>` with zero embedded whitespace) + strict `Reader` self-parse check. `windowsPE` emits `Microsoft-Windows-International-Core-WinPE` (keyboard-only `InputLocale`) plus optional `LabConfig` (`bypass_tpm_checks = true`); `specialize` sets `BypassNRO` and runs `SPECIALIZE_EXTRACT_COMMAND` (must stay <= 259 chars), which loads `C:\Windows\Panther\unattend.xml` and runs the embedded `<ExtractScript>` to copy `console-setup.ps1` to `C:\LobotomyOS`; `oobeSystem` emits `Microsoft-Windows-International-Core` (skipping duplicate Region/Keyboard prompts), keeps `HideWirelessSetupInOOBE = false` (the network page only appears without a wired connection), creates local admin account, optional `<AutoLogon>`, and `<FirstLogonCommands>` (<= 1024 chars) preferring `C:\LobotomyOS\console-setup.ps1`, then searching `[System.IO.DriveInfo]::GetDrives()`, with `-ExecutionPolicy Bypass`. The full `console-setup.ps1` is embedded last in an `<Extensions xmlns="urn:lobotomyos:kit">` element, which Windows Setup ignores. |
| `src/ps_generator.rs` | Generates `console-setup.ps1` | Must target **Windows PowerShell 5.1** (no PowerShell 7-only syntax like `&&`, `||`, `??`, `?:`). Escape all interpolated strings with `escape_ps_single_quoted()` (doubling ASCII `'` and Unicode smart single quotes). Logs everything to `C:\LobotomyOS\setup.log` and displays a fullscreen dark-mode WinForms progress screen (`LobotomySplashScreen` + custom-painted `LobotomyProgressBar` on a dedicated STA thread, safely degrading in non-interactive sessions and tearing down in `finally`). Before `winget`, waits up to 180 s for internet (`Test-InternetReady`) and retries each package once. Supports `Playnite`, `Steam`, `RetroArch`, `EsDe`, `Custom`, and `Desktop`. Helper `.ps1` scripts get `.cmd` wrappers via `Write-ElevatedCmdWrapper` (`fltmc` admin check, `--elevated` loop guard, ASCII, `goto` labels rather than parenthesized blocks). Emergency fallback (`Ctrl+Alt+Shift+E` -> `explorer.exe`) uses a zero-polling Win32 `RegisterHotKey` C# window registered via an `AtLogOn` Scheduled Task (`-RunLevel Limited`, first instance started with `Start-ScheduledTask`); when `GetShellWindow()` is zero it temporarily sets `HKCU\...\Winlogon\Shell = explorer.exe` (guarded by the `HKCU\Software\LobotomyOS\ShellOverrideActive` marker, removed after 20 s or on next listener start, never overwriting a pre-existing per-user shell). The C# lives in a PowerShell `@"..."@` here-string: no `$`, no backticks, and no line may start with `"@`. |
| `src/drive_utils.rs` | Removable USB detection & kit writer | Uses `windows-sys` (`DRIVE_REMOVABLE == 2`) on Windows; lists unformatted (RAW, `ERROR_UNRECOGNIZED_VOLUME`) sticks with `has_filesystem = false` and skips every other unreadable drive (empty card readers, locked volumes). Records `volume_serial` so the GUI can detect swapped sticks (`same_volume_as`). Verifies `sources\install.wim`, `sources\install.esd`, or `sources\install.swm`. Writes `autounattend.xml` as **UTF-8 without BOM (CRLF)** and `console-setup.ps1` as **UTF-8 with BOM (`EF BB BF`, CRLF)** for PowerShell 5.1 compatibility. `clean_path_input()` strips Explorer "Copy as path" quotes. Safely degrades to `Vec::new()` on non-Windows hosts. |
| `src/usb_flasher.rs` | Direct Windows 11 ISO-to-USB flasher | Never modifies or redistributes the user's official Windows 11 ISO. Validates `.iso` path, rejects `C:` and ISOs on mapped network drives (invisible to the elevated worker), mounts & verifies Windows installation media (`install.wim`/`.esd`/`.swm` + UEFI boot files) **before** wiping, verifies `BusType == USB`, `!IsSystem && !IsBoot`, and (when known) that `Win32_LogicalDisk.VolumeSerialNumber` still matches `expected_volume_serial`, formats UEFI FAT32 (<= 32 GB), auto-splits >4 GB `install.wim` via built-in `dism.exe /Split-Image`, copies kit files, and always dismounts the ISO in `finally`. Streams progress live over `mpsc` to the GUI. |
| `src/iso_builder.rs` | Pure-Rust ISO 9660 + Joliet `kit.iso` builder | Zero external dependencies. Builds spec-compliant ECMA-119 PVD + Joliet UCS-2 Level 3 SVD (`%/E`) with root `autounattend.xml` and `console-setup.ps1` sharing identical file extents (with matching BOM/CRLF encodings). |
| `src/preset.rs` | JSON preset save/load | Schema-versioned JSON (`PRESET_SCHEMA_VERSION = 1`). `save_preset(..., include_password: false)` strips passwords by default to prevent accidental credential leaks; `apply_loaded_preset()` keeps an already-entered password when the loaded preset has none. |
| `src/ui.rs` & `src/main.rs` | Dark-mode `eframe`/`egui` GUI | UI only — keep generation, validation, ISO building, USB flashing, preset serialization, and disk I/O in `src/lib.rs` modules. Collapses advanced options by default, provides hoverable `i` tooltips and `(Recommended)` labels on selectable options, requires explicit erase confirmation before flashing a USB stick (re-scanning drives when the flash is requested and again on confirmation so a swapped stick is never erased), and disables/unchecks Shell Replacement when `Standard Desktop` is selected. Release builds set `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`. |
| `build.rs` & `assets/` | App icon & Windows `.exe` embedding | `assets/icon.png` (256×256 RGBA) is loaded at runtime by `src/main.rs` via `ViewportBuilder::with_icon`. `build.rs` compiles `assets/lobotomy-os.rc` + `assets/icon.ico` (16–256px) into `lobotomy-os.exe` using `windres` (GNU) or `rc.exe` (MSVC). |
| `tests/integration_tests.rs` | Automated verification suite | Tests validation (usernames, passwords, custom `.exe` paths/args), XML round-trip & escaping, drive checks, file encodings, binary ISO 9660 + Joliet parsing, preset redaction, USB flash quoting/path resolution, and (on Windows) real PowerShell 5.1 AST parsing across all 24 launcher/shell/fallback combinations + C# `Add-Type` compilation of both the fullscreen first-boot progress screen and the emergency fallback listener. Windows-only runtime tests also execute the embedded `<ExtractScript>` against a generated answer file (byte-exact `console-setup.ps1`), run the helper-script block in a temp dir with registry writes stubbed (parsing the generated `apply-shell.ps1`/`restore-desktop.ps1` and checking the `.cmd` wrappers), and compare `GetVolumeInformationW` serials with WMI. Never execute the generated `.cmd` wrappers in tests: on an elevated host they modify the real Winlogon shell. |

---

## 3. Multi-Agent & Multi-Device Git Workflow

Because multiple agents on different machines will work on this repository, follow these rules to avoid conflicts and lost work:

1. **Sync before starting:**
   ```bash
   git fetch origin
   git checkout main
   git pull --rebase origin main
   ```
2. **Use isolated branches for non-trivial changes:**
   - Branch naming: `agent/<device-or-agent>/<short-topic>` (e.g., `agent/laptop-codex/cli-mode`, `agent/desktop-agy/controller-nav`).
   - Do not force-push `main`. Merge via PR or fast-forward after pulling the latest `main`.
3. **Avoid colliding edits:**
   - Check open GitHub Issues / Pull Requests / remote branches (`git branch -r`) before picking up work so two agents don't implement the same feature simultaneously.
   - Keep changes focused on a single concern per commit/PR.
4. **GitHub Email Privacy (Important for every new device):**
   - This repository's owner (`lukasvx`) has GitHub's *block pushes exposing private email* protection enabled (`GH007`).
   - On every new device clone, configure the local repo email before committing:
     ```bash
     git config user.email "224168075+lukasvx@users.noreply.github.com"
     ```
5. **Never commit transient or generated artifacts:**
   - Keep `/target/`, `lobotomy-kit/`, and `*.iso` untracked (covered by `.gitignore`).

---

## 4. Development & Cross-Platform Setup

### Prerequisites
- **Rust stable toolchain** (`rustup` / `cargo`, edition 2021) with `rustfmt` and `clippy`.
- **Windows:** Works with either `x86_64-pc-windows-msvc` (Visual Studio C++ Build Tools) or `x86_64-pc-windows-gnu` (self-contained bundled MinGW linker via `rustup`).
- **Linux:** Requires GTK/X11/OpenGL dev headers (`libgtk-3-dev`, `libxcb-render0-dev`, `libxcb-shape0-dev`, `libxcb-xfixes0-dev`, `libxkbcommon-dev`, `libgl1-mesa-dev`, `pkg-config`).

### Platform Differences Across Devices
- **Windows devices & `windows-latest` CI:** Run the GUI (`cargo run`), test real USB detection, and execute the **full** test suite including PowerShell 5.1 AST parsing and C# `Add-Type` compilation.
- **macOS / Linux devices:** Can edit all modules and run unit/XML/ISO/preset/encoding tests (`cargo test`). Windows-only checks in `src/drive_utils.rs` and `tests/integration_tests.rs` cleanly compile/skip when `cfg(not(windows))`, **and `.github/workflows/ci.yml` automatically runs full Windows PowerShell 5.1 AST + C# verification on every push/PR.**

---

## 5. Verification Checklist Before Pushing

Run the full verification suite before every commit/push:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --verbose
```

Confirm:
- [ ] `cargo fmt` and `cargo clippy --all-targets -- -D warnings` pass with zero warnings.
- [ ] All integration tests pass (including Windows PowerShell 5.1 AST & C# `Add-Type` checks when on Windows or Windows CI).
- [ ] Any new user input is validated in `src/config.rs` and properly escaped in both XML (`quick-xml`) and PowerShell (`escape_ps_single_quoted`).
- [ ] Any new Appx debloat target does not overlap `PROTECTED_APPX_NAMES` in `src/ps_generator.rs`.
- [ ] PowerShell additions remain 100% compatible with **Windows PowerShell 5.1** and log actions/errors via `Write-Log`.
- [ ] If module contracts, file layout, or workflows change, update this `AGENTS.md` in the same PR/commit.

---

## 6. Roadmap / To-Do

- **Controller Recovery Menu (XInput):** Add an optional gamepad button chord alongside `Ctrl+Alt+Shift+E` to open a TV-friendly quick recovery menu (*Launch Desktop*, *Wi-Fi/Bluetooth*, *Restart Launcher*, *Restore Desktop*, *Reboot/Shutdown*).
- **Optional Post-Install Extras:** Configurable optional `winget` gaming utility checkboxes (e.g., Discord, Moonlight, Sunshine, Heroic Games Launcher) with strict allowlist validation.
- **Live Preview Drawer in GUI:** Let users inspect the generated `autounattend.xml` and `console-setup.ps1` directly inside the app before writing to USB / `kit.iso`.
- **Headless CLI subcommands (`clap`):** Allow running `lobotomy-os generate --preset my.json --iso kit.iso` from scripts/CI while launching the GUI when invoked with no arguments.
