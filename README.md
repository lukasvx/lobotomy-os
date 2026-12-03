# LobotomyOS

**LobotomyOS** is a legal, open-source Windows 11 deployment kit builder written in Python (`customtkinter`). It generates an official Windows Setup `autounattend.xml` answer file and a first-boot `console-setup.ps1` PowerShell script that transform a standard, official Windows 11 installation into a streamlined gaming console.

> **Legal Notice:** LobotomyOS does **not** bundle, redistribute, or modify any Windows ISO files, nor does it include any activation or cracking tools. You must supply your own official Windows 11 installation media and valid Windows license from Microsoft.

---

## Features

- **Account & Boot Configuration:** Creates an offline local administrator account (`BypassNRO`, no Microsoft Account required) with an optional password and automatic logon.
- **Console Shell Modes:**
  - **Playnite Fullscreen** (default), **Steam Big Picture**, or **Standard Desktop**.
  - Choose between **Winlogon Shell Replacement** (replaces `explorer.exe` directly for a console-style boot) or **Autostart only**.
- **Safe Debloat & Gaming Tweaks:**
  - Removes consumer bloatware (Teams, Widgets, Copilot, Bing/Office hub/Xbox overlay bloat) while explicitly preserving **Microsoft Store**, **App Installer (`winget`)**, **Xbox Identity & Gaming Services**, and **kernel-level Anti-Cheat dependencies**.
  - Disables Windows Telemetry (`DiagTrack`), Advertising ID, and Start Menu suggestions/ads.
  - Disables GameDVR and background apps.
  - Configures the **High Performance** power plan and disables AC sleep timeouts.
  - Optional Windows 11 `LabConfig` TPM / RAM / SecureBoot bypasses for legacy hardware or test VMs.
- **Automated Gaming Setup via `winget`:** Silently installs Visual C++ 2015–2022 Redistributables (`x64` & `x86`) and your chosen console launcher (`Playnite.Playnite` or `Valve.Steam`).
- **Emergency Desktop Fallback (`Ctrl+Alt+Shift+E`):** Registers a lightweight, zero-polling Win32 hotkey listener as a logon Scheduled Task that launches `explorer.exe` on demand if the console shell crashes or desktop access is needed.
- **Target Auto-Detection & Logging:** Auto-detects removable USB drives verified to contain `sources\install.wim` or `sources\install.esd`, or exports to a local folder for VirtualBox VM testing. First-boot actions and errors are logged to `C:\LobotomyOS\setup.log`.

---

## Project Structure

```text
lobotomy-os/
├── main.py             # CustomTkinter dark-mode desktop GUI
├── config.py           # Configuration dataclass & Windows input validation
├── xml_generator.py    # Validated Windows 11 autounattend.xml generator
├── ps_generator.py     # console-setup.ps1 & emergency fallback script generator
├── drive_utils.py      # Removable USB detection & deployment kit writer
├── tests/              # Automated unit & PowerShell syntax verification tests
├── requirements.txt
├── LICENSE             # MIT License
└── README.md
```

---

## Quick Start

### 1. Prerequisites
- **Windows 10 or Windows 11**
- **Python 3.10+** (with `tkinter` included, standard on official Python Windows installers)

### 2. Install Dependencies & Run
```powershell
python -m venv .venv
.\.venv\Scripts\Activate.ps1
pip install -r requirements.txt
python main.py
```

---

## Deploying to an Official Windows 11 USB Drive

1. Create a standard Windows 11 installation USB using Microsoft's official Media Creation Tool or Rufus with an official Microsoft Windows 11 ISO.
2. Plug in the USB drive and open **LobotomyOS** (click **Refresh** if you plugged it in after launch).
3. Select the verified USB drive from **Target Output** (LobotomyOS verifies `sources\install.wim` or `sources\install.esd` exists).
4. Configure your username, console launcher, and tweaks, then click **Perform Lobotomy (Generate Kit)**.
5. Boot the target PC from the USB drive. Windows Setup will automatically detect `autounattend.xml` at the root of the USB, create your local account, skip Microsoft Account prompts, and run `console-setup.ps1` automatically on first logon.

---

## Step-by-Step: Testing in VirtualBox (`kit.iso` Method)

You can safely test your generated kit in **Oracle VirtualBox** without modifying the official Windows 11 ISO by packing the generated files into a tiny secondary `kit.iso` and attaching it alongside the Windows 11 ISO.

### Step 1: Export the Kit to a Local Folder
1. Launch `python main.py`.
2. Choose your desired options. *(Tip: enable **Bypass Windows 11 TPM / RAM / SecureBoot checks** if your VM does not have vTPM/Secure Boot enabled.)*
3. Under **Target Output**, select **Export to Local Folder (VM / kit.iso)** and pick a folder (e.g., `C:\Users\<you>\lobotomy-kit`).
4. Click **Perform Lobotomy (Generate Kit)**. Verify the folder now contains:
   - `autounattend.xml`
   - `console-setup.ps1`

### Step 2: Pack the Folder into `kit.iso`
Create an ISO image containing `autounattend.xml` and `console-setup.ps1` at its **root** directory using any standard ISO tool:

- **Using ImgBurn / AnyBurn / PowerISO (GUI):** Create an ISO image from files/folders, add `autounattend.xml` and `console-setup.ps1` to the root, and save as `kit.iso`.
- **Using Windows ADK (`oscdimg.exe`) in PowerShell:**
  ```powershell
  oscdimg.exe -n -m -o "C:\Users\<you>\lobotomy-kit" "C:\Users\<you>\kit.iso"
  ```
- **Using `mkisofs` / `xorriso` (WSL or MSYS2):**
  ```bash
  xorriso -as mkisofs -J -R -V "LOBOTOMYKIT" -o kit.iso /path/to/lobotomy-kit/
  ```

### Step 3: Create the VirtualBox VM (Skip Unattended Installation!)
1. Open **VirtualBox** and click **New**.
2. Name the VM (e.g., `LobotomyOS-Test`), select your **official Windows 11 ISO** under **ISO Image**.
3. **IMPORTANT:** Check the box **"Skip Unattended Installation"**.
   - *Why?* VirtualBox's built-in unattended installer injects its own answer file that will conflict with LobotomyOS's `autounattend.xml`.
4. Allocate at least **4 GB RAM** (8 GB recommended), **2+ CPU cores**, and a **50 GB+ virtual disk**. Finish creating the VM.

### Step 4: Attach `kit.iso` as a Second Optical Drive
1. Select the VM and click **Settings** → **Storage**.
2. Confirm your official **Windows 11 ISO** is attached to the primary optical drive.
3. Click the **Add Optical Drive** icon on the SATA controller and attach your **`kit.iso`** as a **second CD/DVD drive**.
   - Windows Setup automatically scans all attached removable/optical drives for `autounattend.xml` at root, and `FirstLogonCommands` will automatically locate `console-setup.ps1` on the `kit.iso` drive on first boot.
4. Ensure **Network** is enabled (NAT) so `winget` can download Playnite/Steam and Visual C++ runtimes during first boot.

### Step 5: Boot & Observe First-Boot Automation
1. Start the VM and complete the standard Windows Setup language/edition/disk selection prompts.
2. After Windows installs and reboots:
   - OOBE and Microsoft Account prompts are bypassed automatically.
   - Your local user account is created and logged in automatically (if Auto-Login is enabled).
   - `console-setup.ps1` runs automatically, logging all progress to `C:\LobotomyOS\setup.log`.
   - Once complete, the VM reboots into your selected console shell.
3. Press **`Ctrl+Alt+Shift+E`** at any time to test the emergency desktop fallback (`explorer.exe`).
4. To undo Winlogon Shell replacement inside the VM, run `C:\LobotomyOS\restore-desktop.ps1` as Administrator and reboot.

---

## Troubleshooting & Logs

- **First-boot setup log:** `C:\LobotomyOS\setup.log`
- **Emergency fallback log:** `C:\LobotomyOS\fallback.log`
- **Restore desktop script:** `C:\LobotomyOS\restore-desktop.ps1`
- **Manual shell apply script (created if offline during install):** `C:\LobotomyOS\apply-shell.ps1`

---

## License

Released under the [MIT License](LICENSE).
