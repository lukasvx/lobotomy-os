# AGENTS.md — Multi-Agent & Multi-Device Collaboration Guide

This file provides shared context, architectural invariants, and coordination rules for AI agents and human contributors working on **LobotomyOS** across multiple devices. Keep `README.md` focused on end-user documentation; keep engineering/agent coordination details here.

---

## 1. Project Mission & Hard Boundaries

**LobotomyOS** is a legal, open-source (MIT) Windows 11 deployment kit builder written in Python (`customtkinter`). It generates `autounattend.xml` and `console-setup.ps1` to turn a clean, official Windows 11 installation into a dedicated gaming console.

**Non-negotiable rules (never violate these):**
- **No Windows ISO bundling or modification:** Never include, download, patch, or redistribute Windows binaries/ISOs.
- **No activation or cracking tools:** Never add KMS/HWID/activation scripts or license bypasses.
- **Preserve core gaming & OS integrity:** Debloat logic must **never** break Microsoft Store, App Installer (`winget`), Xbox Identity / Gaming Services, or kernel-level Anti-Cheat dependencies (e.g., Defender core, VBS/TPM drivers, Windows Update core).
- **No black-screen bricks:** Shell replacement in `Winlogon\Shell` must always verify the target launcher executable exists before overwriting `explorer.exe`, and always emit `C:\LobotomyOS\restore-desktop.ps1`.

---

## 2. Architecture & Module Contracts

| File | Responsibility | Key Contracts |
| --- | --- | --- |
| `config.py` | `LobotomyConfig` frozen dataclass, `ConsoleLauncher` enum, input validation | All user inputs must pass `validate_config()` before generation. Enforces Windows username limits (1–20 chars, disallowed chars, reserved names) and rejects control characters. |
| `xml_generator.py` | Generates `autounattend.xml` | Uses `xml.etree.ElementTree` (automatic XML escaping) + self-parses output via `ET.fromstring()`. `windowsPE` pass (`LabConfig`) emitted only when `bypass_tpm_checks=True`; `specialize` sets `BypassNRO`; `oobeSystem` creates local admin account, optional `<AutoLogon>`, and `<FirstLogonCommands>` locating `console-setup.ps1` via `[System.IO.DriveInfo]::GetDrives()` with `-ExecutionPolicy Bypass`. |
| `ps_generator.py` | Generates `console-setup.ps1` | Must target **Windows PowerShell 5.1** (no PowerShell 7-only syntax like `&&`, `||`, `??`, `?:`). Escape all interpolated strings with `escape_ps_single_quoted()`. Logs everything to `C:\LobotomyOS\setup.log`. Emergency fallback (`Ctrl+Alt+Shift+E` -> `explorer.exe`) uses a zero-polling Win32 `RegisterHotKey` C# window registered via an `AtLogOn` Scheduled Task (works even without `explorer.exe`). |
| `drive_utils.py` | Removable USB detection & kit writer | Uses `kernel32` (`DRIVE_REMOVABLE == 2`) on Windows; verifies `sources\install.wim` or `sources\install.esd`. Writes `autounattend.xml` as **UTF-8 without BOM (CRLF)** and `console-setup.ps1` as **UTF-8 with BOM (`utf-8-sig`, CRLF)** for PowerShell 5.1 compatibility. Safely degrades to `[]` on non-Windows hosts. |
| `main.py` | Dark-mode `customtkinter` GUI | UI only — keep generation, validation, and disk I/O out of `main.py` and in the core modules. `Standard Desktop` disables/unchecks Shell Replacement automatically. |
| `tests/test_lobotomy_os.py` | Automated verification suite | Tests validation, XML round-trip & escaping, drive checks, file encodings, `py_compile`, and (on Windows) real PowerShell 5.1 AST parsing + C# `Add-Type` compilation of the emergency fallback listener. |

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
   - Branch naming: `agent/<device-or-agent>/<short-topic>` (e.g., `agent/laptop-codex/controller-nav`, `agent/desktop-agy/iso-packer`).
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
   - Keep `lobotomy-kit/`, `*.iso`, `.venv/`, and `__pycache__/` untracked (covered by `.gitignore`).

---

## 4. Development & Cross-Platform Setup

### Prerequisites
- **Python 3.10+** (tested on Python 3.14 on Windows)
- `pip install -r requirements.txt` (`customtkinter>=5.2.2`, `packaging>=23.0`)
- Standard `tkinter` (bundled with official Windows/macOS Python installers; on Linux install `python3-tk`).

### Platform Differences Across Devices
- **Windows devices:** Can run the GUI (`python main.py`), test real USB detection, and run the **full** test suite including PowerShell 5.1 AST parsing and C# `Add-Type` compilation.
- **macOS / Linux devices:** Can edit all modules, run XML/config/encoding unit tests, and work on generators/UI logic. Windows-only checks in `drive_utils.py` and `tests/test_lobotomy_os.py` auto-skip cleanly when `sys.platform != "win32"`, **but any change to `ps_generator.py` or `xml_generator.py` `FIRST_LOGON_COMMAND` must be verified on a Windows host (or Windows CI) before merging to `main`.**

---

## 5. Verification Checklist Before Pushing

Run the full test suite before every commit/push:

```bash
python -m unittest discover -s tests -v
```

Confirm:
- [ ] All unit tests pass (14+ tests; zero skipped Windows PowerShell AST checks when running on Windows).
- [ ] All Python modules compile cleanly (`config.py`, `xml_generator.py`, `ps_generator.py`, `drive_utils.py`, `main.py`).
- [ ] Any new user input is validated in `config.py` and properly escaped in both XML and PowerShell.
- [ ] Any new Appx debloat target is verified not to overlap `PROTECTED_APPX_NAMES` in `ps_generator.py`.
- [ ] PowerShell additions remain 100% compatible with **Windows PowerShell 5.1** and log actions/errors via `Write-Log`.
- [ ] If module contracts, file layout, or workflows change, update this `AGENTS.md` in the same PR/commit.

---

## 6. Suggested Next Areas of Work

If an agent is picking up improvements, high-value, well-scoped tasks include:
- **GitHub Actions CI (`windows-latest`):** Automatically run `python -m unittest discover -s tests -v` on every push and PR so non-Windows devices still get real PowerShell 5.1 AST + C# compile verification.
- **Optional `kit.iso` builder:** Pure-Python ISO 9660 + Joliet export option (e.g., via `pycdlib`) so VirtualBox users don't need external ISO tools.
- **Additional launchers & profiles:** RetroArch, ES-DE, or custom executable path support with validation.
- **Preset save/load:** Export/import `LobotomyConfig` JSON profiles (excluding passwords by default).
- **Packaging:** PyInstaller single-file Windows `.exe` build script and GitHub Release workflow.
