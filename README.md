<p align="center">
  <img src="assets/icon.png" alt="LobotomyOS Icon" width="112" />
</p>

# LobotomyOS

**LobotomyOS** is a legal, open-source Windows 11 deployment kit builder written in **Rust** (`eframe`/`egui`). It compiles into a single standalone `.exe` and generates an official Windows Setup `autounattend.xml` answer file, a first-boot `console-setup.ps1` PowerShell script, and optionally a ready-to-mount VirtualBox `kit.iso` that transform a clean, official Windows 11 installation into a dedicated gaming console.

> **Legal Notice:** LobotomyOS does **not** bundle, redistribute, or modify any Windows ISO files, nor does it include any activation or cracking tools. You must supply your own official Windows 11 installation media and valid Windows license from Microsoft.

---

## Features

- **Direct Windows 11 ISO-to-USB Flasher (No Rufus Needed):** Select an official Microsoft Windows 11 `.iso` and any 8 GB+ USB stick directly inside LobotomyOS. It verifies the ISO first, formats the USB as bootable UEFI FAT32, automatically splits `sources\install.wim` (>4 GB) via Windows' built-in `dism.exe /Split-Image` so Secure Boot stays enabled, and installs `autounattend.xml` + `console-setup.ps1` automatically.
- **Beginner-Friendly Dark-Mode GUI:** Single standalone Rust binary (`eframe`/`egui`) with `(Recommended)` labels, hoverable info (`i`) tooltips on every option, and power-user settings tucked cleanly into a collapsed **Advanced Options** section.
- **Account & Boot Configuration:** Creates an offline local administrator account (`BypassNRO`, no Microsoft Account required) with an optional password and automatic logon.
- **Console Shell Modes & Launchers:**
  - **Playnite Fullscreen** (default), **Steam Big Picture**, **RetroArch**, **ES-DE (EmulationStation)**, **Custom Executable** (`.exe` + optional arguments), or **Standard Desktop**.
  - Choose between **Winlogon Shell Replacement** (verifies the launcher executable exists on disk before replacing `explorer.exe`, and always writes `C:\LobotomyOS\restore-desktop.cmd`) or **Autostart only**.
- **Built-In Pure-Rust `kit.iso` Builder:** Generates a standards-compliant ISO 9660 + Joliet `kit.iso` directly from the app — no external `oscdimg`, `ImgBurn`, or `xorriso` tools required for VirtualBox VM testing.
- **JSON Preset Save & Load:** Export and import reusable configuration profiles (passwords are stripped automatically by default for safe sharing).
- **Safe Debloat & Gaming Tweaks:**
  - Removes consumer bloatware (Teams, Widgets, Copilot, Bing/Office hub/Xbox overlay bloat) while explicitly preserving **Microsoft Store**, **App Installer (`winget`)**, **Xbox Identity & Gaming Services**, and **kernel-level Anti-Cheat dependencies**.
  - Disables Windows Telemetry (`DiagTrack`), Advertising ID, and Start Menu suggestions/ads.
  - Disables GameDVR and background apps.
  - Configures the **High Performance** power plan and disables AC sleep timeouts.
  - **Living-Room Console Tweaks:** Disables the Lock Screen & wake sign-in prompt, enables Windows Game Mode & Hardware-Accelerated GPU Scheduling (HAGS), disables USB Selective Suspend (prevents wireless controller disconnects), turns off Sticky/Filter Keys popups, and prevents surprise Windows Update auto-reboots while signed in (keeping Windows Update intact).
  - Optional Windows 11 `LabConfig` TPM / RAM / SecureBoot / Storage / CPU bypasses for legacy hardware or test VMs.
- **Automated Gaming Setup via `winget`:** Silently installs Visual C++ 2015–2022 Redistributables (`x64` & `x86`) and supported console launchers (`Playnite.Playnite`, `Valve.Steam`, or `Libretro.RetroArch`). First-boot setup waits up to 3 minutes for an internet connection and retries each package once.
- **Works Without the USB After Install:** `console-setup.ps1` is also embedded in `autounattend.xml` and copied to `C:\LobotomyOS` during Windows Setup, so first-boot setup still runs if you unplug the USB stick at the first reboot.
- **Emergency Desktop Fallback (`Ctrl+Alt+Shift+E`):** Registers a lightweight, zero-polling Win32 `RegisterHotKey` listener as an `AtLogOn` Scheduled Task that launches `explorer.exe` on demand if the console shell crashes or desktop access is needed. When no desktop shell is running, it briefly sets a per-user shell override so Explorer starts as the full desktop rather than a folder window.
- **Target Auto-Detection & Logging:** Auto-detects removable USB drives (formatted or unformatted sticks for direct flashing, and drives verified to contain `sources\install.wim`, `install.esd`, or `install.swm`), exports to a local folder, or builds `kit.iso`. First-boot actions and errors are logged to `C:\LobotomyOS\setup.log`.

---

## Project Structure

```text
lobotomy-os/
├── Cargo.toml                  # Crate manifest & release profile
├── build.rs                    # Embeds Windows .exe icon (GNU windres & MSVC rc.exe)
├── assets/
│   ├── icon.png                # 256x256 rounded transparent app icon (runtime window/taskbar)
│   ├── icon.ico                # Multi-resolution Windows .exe icon (16px–256px)
│   └── lobotomy-os.rc          # Windows resource script for icon embedding
├── src/
│   ├── lib.rs                  # Core library exports
│   ├── main.rs                 # Desktop GUI entry point
│   ├── ui.rs                   # Dark-mode eframe/egui desktop GUI
│   ├── config.rs               # LobotomyConfig, ConsoleLauncher & Windows input validation
│   ├── xml_generator.rs        # Validated Windows 11 autounattend.xml generator (quick-xml)
│   ├── ps_generator.rs         # Windows PowerShell 5.1 console-setup.ps1 & fallback generator
│   ├── drive_utils.rs          # Win32 removable USB detection & CRLF/BOM kit writer
│   ├── usb_flasher.rs          # Native Windows 11 ISO-to-USB UEFI FAT32 flasher (auto DISM split)
│   ├── iso_builder.rs          # Pure-Rust ISO 9660 + Joliet kit.iso builder
│   └── preset.rs               # JSON preset save/load (password-redacted by default)
├── tests/
│   └── integration_tests.rs    # Config, XML, ISO, preset & Windows PowerShell 5.1 AST / C# tests
├── .github/workflows/          # Windows/Linux CI & standalone .exe Release workflow
├── LICENSE                     # MIT License
└── README.md
```

---

## Quick Start

### 1. Prerequisites
- **Windows 10 or Windows 11** (for USB detection & running the Windows binary; core library/tests also build on Linux/macOS)
- **Rust toolchain** (`rustup` / `cargo`, edition 2021+)

### 2. Build & Run
```powershell
cargo run --release
```

To build a standalone release executable at `target\release\lobotomy-os.exe`:
```powershell
cargo build --release
```

To run the full automated verification suite (including Windows PowerShell 5.1 AST parsing & C# `Add-Type` compilation on Windows):
```powershell
cargo test --verbose
```

---

## Flashing a Bootable Windows 11 Console USB (No Rufus Needed)

1. Download an **official Windows 11 `.iso`** from Microsoft.
2. Plug in an **8 GB+ USB stick** and open **LobotomyOS** (`lobotomy-os.exe`).
3. Set your username (password optional) and choose your console launcher (default: **Playnite Fullscreen (Recommended)**). *(Optional: expand **Advanced Options** to customize shell replacement, debloat tweaks, TPM bypasses, recovery hotkey, or presets.)*
4. Under **Target Output**, keep **Flash Windows 11 ISO + Kit to USB (Recommended)** selected, browse to your official Windows 11 `.iso`, select your USB stick, and click **Flash Windows 11 USB & Perform Lobotomy**.
5. Confirm the erase dialog and approve the Windows UAC prompt. LobotomyOS formats the USB as UEFI FAT32, copies Windows Setup (automatically splitting `install.wim` >4 GB via DISM for Secure Boot compatibility), and writes `autounattend.xml` + `console-setup.ps1`.
6. Boot your console PC from the USB stick — Windows installs with zero Microsoft Account prompts and reboots straight into your console launcher. After the usual Windows Setup disk/edition prompts, OOBE needs no input when Ethernet is connected; on Wi-Fi-only PCs, Windows shows its network page once so you can join Wi-Fi (first-boot setup needs internet to install your launcher).

*(Already have a Windows 11 USB created with Media Creation Tool or Rufus? Switch Installation Method to **Add Kit to Existing Windows 11 USB** to add LobotomyOS without erasing the stick.)*

---

## Step-by-Step: Testing in VirtualBox (`kit.iso` Method)

You can safely test your generated kit in **Oracle VirtualBox** without modifying the official Windows 11 ISO by building a tiny secondary `kit.iso` directly inside LobotomyOS and attaching it alongside the official Windows 11 ISO.

### Step 1: Build `kit.iso` Directly in LobotomyOS
1. Launch `lobotomy-os.exe` (`cargo run --release`).
2. Choose your desired options. *(Tip: enable **Bypass Windows 11 TPM / RAM / SecureBoot checks** if your VM does not have vTPM/Secure Boot enabled.)*
3. Under **Target Output**, select **Build VirtualBox kit.iso (ISO 9660 + Joliet)** and choose where to save `kit.iso`.
4. Click **Perform Lobotomy (Build kit.iso)**. LobotomyOS generates a standards-compliant ISO image containing `autounattend.xml` and `console-setup.ps1` at the root directory.

### Step 2: Create the VirtualBox VM (Skip Unattended Installation!)
1. Open **VirtualBox** and click **New**.
2. Name the VM (e.g., `LobotomyOS-Test`), select your **official Windows 11 ISO** under **ISO Image**.
3. **IMPORTANT:** Check the box **"Skip Unattended Installation"**.
   - *Why?* VirtualBox's built-in unattended installer injects its own answer file that will conflict with LobotomyOS's `autounattend.xml`.
4. Allocate at least **4 GB RAM** (8 GB recommended), **2+ CPU cores**, and a **50 GB+ virtual disk**. Finish creating the VM.

### Step 3: Attach `kit.iso` as a Second Optical Drive
1. Select the VM and click **Settings** → **Storage**.
2. Confirm your official **Windows 11 ISO** is attached to the primary optical drive.
3. Click the **Add Optical Drive** icon on the SATA controller and attach your **`kit.iso`** as a **second CD/DVD drive**.
   - Windows Setup automatically scans all attached removable/optical drives for `autounattend.xml` at root. On first boot, `FirstLogonCommands` runs the copy of `console-setup.ps1` that Setup extracted to `C:\LobotomyOS`, falling back to the one on the `kit.iso` drive.
4. Ensure **Network** is enabled (NAT) so `winget` can download your launcher and Visual C++ runtimes during first boot.

### Step 4: Boot & Observe First-Boot Automation
1. Start the VM and complete the standard Windows Setup language/edition/disk selection prompts.
2. After Windows installs and reboots:
   - OOBE and Microsoft Account prompts are bypassed automatically (the network page appears only if no wired connection is up).
   - Your local user account is created and logged in automatically (if Auto-Login is enabled).
   - `console-setup.ps1` runs automatically, logging all progress to `C:\LobotomyOS\setup.log`.
   - Once complete, the VM reboots into your selected console shell.
3. Press **`Ctrl+Alt+Shift+E`** at any time to test the emergency desktop fallback (`explorer.exe`).
4. To undo Winlogon Shell replacement inside the VM, double-click `C:\LobotomyOS\restore-desktop.cmd` (it requests Administrator rights) and reboot.

---

## Troubleshooting & Logs

- **First-boot setup log:** `C:\LobotomyOS\setup.log`
- **Emergency fallback log:** `C:\LobotomyOS\fallback.log`
- **Restore desktop:** double-click `C:\LobotomyOS\restore-desktop.cmd`, then reboot. It requests Administrator rights and runs `restore-desktop.ps1` with `-ExecutionPolicy Bypass`; running the `.ps1` directly is blocked by Windows 11's default execution policy.
- **Apply the console shell later (created if offline or launcher not yet installed):** double-click `C:\LobotomyOS\apply-shell.cmd`, then reboot.
- **Stuck in the launcher?** Press `Ctrl+Alt+Shift+E` for the desktop, or press `Ctrl+Shift+Esc` → **Run new task** → `C:\LobotomyOS\restore-desktop.cmd`.

---

## License

Released under the [MIT License](LICENSE).
