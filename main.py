"""LobotomyOS — Windows 11 Gaming Console Deployment Kit Builder (GUI)."""

from __future__ import annotations

from datetime import datetime
from pathlib import Path
import tkinter as tk
from tkinter import filedialog, messagebox

import customtkinter as ctk

from config import ConsoleLauncher, LobotomyConfig, validate_config
from drive_utils import (
    DetectedDrive,
    detect_windows_install_usbs,
    write_deployment_kit,
)
from ps_generator import generate_console_setup_ps1
from xml_generator import generate_autounattend_xml

APP_TITLE = "LobotomyOS"
APP_VERSION = "1.0.0"
LOCAL_FOLDER_OPTION = "Export to Local Folder (VM / kit.iso)"

# Minimalist dark palette
BG_WINDOW = "#0E1116"
BG_CARD = "#161B22"
BG_INPUT = "#0D1117"
BG_LOG = "#0B0E14"
BORDER_SUBTLE = "#262C36"
BORDER_INPUT = "#30363D"
TEXT_PRIMARY = "#E6EDF3"
TEXT_MUTED = "#8B949E"
ACCENT = "#2EA09C"
ACCENT_HOVER = "#38B6B1"
BTN_SECONDARY = "#21262D"
BTN_SECONDARY_HOVER = "#30363D"


class LobotomyOSApp(ctk.CTk):
    """Main desktop window for the LobotomyOS deployment kit builder."""

    def __init__(self) -> None:
        super().__init__()

        ctk.set_appearance_mode("dark")
        ctk.set_default_color_theme("dark-blue")

        self.title(f"{APP_TITLE} — Console Deployment Kit Builder")
        self.geometry("940x760")
        self.minsize(840, 680)
        self.configure(fg_color=BG_WINDOW)

        # State variables
        self._verified_drives: dict[str, DetectedDrive] = {}
        self._password_visible = False

        self.username_var = tk.StringVar(value="Console")
        self.password_var = tk.StringVar(value="")
        self.auto_login_var = tk.BooleanVar(value=True)

        self.launcher_var = tk.StringVar(value=ConsoleLauncher.PLAYNITE.value)
        self.shell_replacement_var = tk.BooleanVar(value=True)

        self.remove_bloat_var = tk.BooleanVar(value=True)
        self.disable_telemetry_var = tk.BooleanVar(value=True)
        self.disable_gamedvr_var = tk.BooleanVar(value=True)
        self.high_perf_power_var = tk.BooleanVar(value=True)
        self.bypass_tpm_var = tk.BooleanVar(value=False)

        self.emergency_fallback_var = tk.BooleanVar(value=True)

        self.target_option_var = tk.StringVar(value=LOCAL_FOLDER_OPTION)
        self.local_folder_var = tk.StringVar(value=str((Path.cwd() / "lobotomy-kit").resolve()))

        # Build UI
        self._build_layout()
        self._on_launcher_changed(self.launcher_var.get())
        self._refresh_drives(initial=True)

    # ------------------------------------------------------------------
    # UI Construction
    # ------------------------------------------------------------------
    def _build_layout(self) -> None:
        self.grid_columnconfigure(0, weight=1)
        self.grid_rowconfigure(1, weight=1)

        self._build_header()

        body = ctk.CTkFrame(self, fg_color="transparent")
        body.grid(row=1, column=0, sticky="nsew", padx=20, pady=(4, 10))
        body.grid_columnconfigure(0, weight=1, uniform="col")
        body.grid_columnconfigure(1, weight=1, uniform="col")
        body.grid_rowconfigure(0, weight=1)

        left_col = ctk.CTkFrame(body, fg_color="transparent")
        left_col.grid(row=0, column=0, sticky="nsew", padx=(0, 8))
        left_col.grid_columnconfigure(0, weight=1)

        right_col = ctk.CTkFrame(body, fg_color="transparent")
        right_col.grid(row=0, column=1, sticky="nsew", padx=(8, 0))
        right_col.grid_columnconfigure(0, weight=1)

        self._build_account_card(left_col, row=0)
        self._build_shell_card(left_col, row=1)
        self._build_fallback_card(left_col, row=2)

        self._build_tweaks_card(right_col, row=0)
        self._build_target_card(right_col, row=1)

        self._build_action_and_log()

    def _build_header(self) -> None:
        header = ctk.CTkFrame(self, fg_color="transparent")
        header.grid(row=0, column=0, sticky="ew", padx=22, pady=(16, 8))
        header.grid_columnconfigure(0, weight=1)

        brand_row = ctk.CTkFrame(header, fg_color="transparent")
        brand_row.grid(row=0, column=0, sticky="w")

        ctk.CTkLabel(
            brand_row,
            text=APP_TITLE,
            font=ctk.CTkFont(family="Segoe UI", size=22, weight="bold"),
            text_color=TEXT_PRIMARY,
        ).pack(side="left")

        ctk.CTkLabel(
            brand_row,
            text=f"  v{APP_VERSION}  •  Windows 11 Console Deployment Kit Builder",
            font=ctk.CTkFont(family="Segoe UI", size=12),
            text_color=TEXT_MUTED,
        ).pack(side="left", pady=(4, 0))

        ctk.CTkLabel(
            header,
            text="Official Windows 11 Media Only  •  No ISO Bundling  •  MIT Open-Source",
            font=ctk.CTkFont(family="Segoe UI", size=11),
            text_color=TEXT_MUTED,
        ).grid(row=0, column=1, sticky="e", pady=(4, 0))

    def _create_card(self, parent: ctk.CTkFrame, title: str, row: int, pady: tuple[int, int] = (0, 10)) -> ctk.CTkFrame:
        card = ctk.CTkFrame(
            parent,
            fg_color=BG_CARD,
            border_width=1,
            border_color=BORDER_SUBTLE,
            corner_radius=10,
        )
        card.grid(row=row, column=0, sticky="ew", pady=pady)
        card.grid_columnconfigure(0, weight=1)

        ctk.CTkLabel(
            card,
            text=title.upper(),
            font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"),
            text_color=ACCENT,
        ).grid(row=0, column=0, sticky="w", padx=14, pady=(11, 6))

        return card

    def _build_account_card(self, parent: ctk.CTkFrame, row: int) -> None:
        card = self._create_card(parent, "Account & Boot", row=row)

        ctk.CTkLabel(
            card,
            text="Local Username",
            font=ctk.CTkFont(family="Segoe UI", size=12),
            text_color=TEXT_PRIMARY,
        ).grid(row=1, column=0, sticky="w", padx=14, pady=(2, 2))

        self.username_entry = ctk.CTkEntry(
            card,
            textvariable=self.username_var,
            placeholder_text="e.g. Console",
            fg_color=BG_INPUT,
            border_color=BORDER_INPUT,
            text_color=TEXT_PRIMARY,
            height=34,
        )
        self.username_entry.grid(row=2, column=0, sticky="ew", padx=14, pady=(0, 8))

        ctk.CTkLabel(
            card,
            text="Password (optional — leave blank for passwordless console boot)",
            font=ctk.CTkFont(family="Segoe UI", size=12),
            text_color=TEXT_PRIMARY,
        ).grid(row=3, column=0, sticky="w", padx=14, pady=(0, 2))

        pw_row = ctk.CTkFrame(card, fg_color="transparent")
        pw_row.grid(row=4, column=0, sticky="ew", padx=14, pady=(0, 10))
        pw_row.grid_columnconfigure(0, weight=1)

        self.password_entry = ctk.CTkEntry(
            pw_row,
            textvariable=self.password_var,
            placeholder_text="Optional password",
            show="*",
            fg_color=BG_INPUT,
            border_color=BORDER_INPUT,
            text_color=TEXT_PRIMARY,
            height=34,
        )
        self.password_entry.grid(row=0, column=0, sticky="ew", padx=(0, 6))

        self.pw_toggle_btn = ctk.CTkButton(
            pw_row,
            text="Show",
            width=60,
            height=34,
            fg_color=BTN_SECONDARY,
            hover_color=BTN_SECONDARY_HOVER,
            text_color=TEXT_PRIMARY,
            command=self._toggle_password_visibility,
        )
        self.pw_toggle_btn.grid(row=0, column=1)

        self.auto_login_switch = ctk.CTkSwitch(
            card,
            text="Enable Auto-Login on Boot",
            variable=self.auto_login_var,
            progress_color=ACCENT,
            button_color=TEXT_PRIMARY,
            font=ctk.CTkFont(family="Segoe UI", size=12),
            text_color=TEXT_PRIMARY,
        )
        self.auto_login_switch.grid(row=5, column=0, sticky="w", padx=14, pady=(0, 12))

    def _build_shell_card(self, parent: ctk.CTkFrame, row: int) -> None:
        card = self._create_card(parent, "Console Shell", row=row)

        ctk.CTkLabel(
            card,
            text="Primary Launcher",
            font=ctk.CTkFont(family="Segoe UI", size=12),
            text_color=TEXT_PRIMARY,
        ).grid(row=1, column=0, sticky="w", padx=14, pady=(2, 4))

        launcher_values = [item.value for item in ConsoleLauncher]
        self.launcher_menu = ctk.CTkOptionMenu(
            card,
            values=launcher_values,
            variable=self.launcher_var,
            fg_color=BG_INPUT,
            button_color=BTN_SECONDARY,
            button_hover_color=BTN_SECONDARY_HOVER,
            dropdown_fg_color=BG_CARD,
            dropdown_hover_color=BTN_SECONDARY,
            text_color=TEXT_PRIMARY,
            height=34,
            command=self._on_launcher_changed,
        )
        self.launcher_menu.grid(row=2, column=0, sticky="ew", padx=14, pady=(0, 10))

        self.shell_replace_switch = ctk.CTkSwitch(
            card,
            text="Shell Replacement (Replace explorer.exe in Winlogon)",
            variable=self.shell_replacement_var,
            progress_color=ACCENT,
            button_color=TEXT_PRIMARY,
            font=ctk.CTkFont(family="Segoe UI", size=12),
            text_color=TEXT_PRIMARY,
            command=self._update_shell_hint,
        )
        self.shell_replace_switch.grid(row=3, column=0, sticky="w", padx=14, pady=(0, 4))

        self.shell_hint_label = ctk.CTkLabel(
            card,
            text="",
            font=ctk.CTkFont(family="Segoe UI", size=11),
            text_color=TEXT_MUTED,
            justify="left",
            wraplength=390,
        )
        self.shell_hint_label.grid(row=4, column=0, sticky="w", padx=14, pady=(0, 12))

    def _build_fallback_card(self, parent: ctk.CTkFrame, row: int) -> None:
        card = self._create_card(parent, "Emergency Fallback", row=row, pady=(0, 0))

        self.fallback_switch = ctk.CTkSwitch(
            card,
            text="Include Ctrl+Alt+Shift+E Desktop Recovery Hotkey",
            variable=self.emergency_fallback_var,
            progress_color=ACCENT,
            button_color=TEXT_PRIMARY,
            font=ctk.CTkFont(family="Segoe UI", size=12),
            text_color=TEXT_PRIMARY,
        )
        self.fallback_switch.grid(row=1, column=0, sticky="w", padx=14, pady=(2, 4))

        ctk.CTkLabel(
            card,
            text=(
                "Installs a lightweight background hotkey listener via Scheduled Task "
                "that launches explorer.exe on demand if the console shell crashes."
            ),
            font=ctk.CTkFont(family="Segoe UI", size=11),
            text_color=TEXT_MUTED,
            justify="left",
            wraplength=390,
        ).grid(row=2, column=0, sticky="w", padx=14, pady=(0, 12))

    def _build_tweaks_card(self, parent: ctk.CTkFrame, row: int) -> None:
        card = self._create_card(parent, "Debloat & Gaming Tweaks", row=row)

        tweaks = [
            (
                self.remove_bloat_var,
                "Remove preinstalled bloatware (Teams, Widgets, Copilot, Xbox bloat)",
            ),
            (
                self.disable_telemetry_var,
                "Disable Windows Telemetry, DiagTrack & Ads",
            ),
            (
                self.disable_gamedvr_var,
                "Disable GameDVR & background apps",
            ),
            (
                self.high_perf_power_var,
                "Set Power Plan to High Performance",
            ),
            (
                self.bypass_tpm_var,
                "Bypass Windows 11 TPM / RAM / SecureBoot checks (optional)",
            ),
        ]

        for idx, (var, label) in enumerate(tweaks, start=1):
            cb = ctk.CTkCheckBox(
                card,
                text=label,
                variable=var,
                fg_color=ACCENT,
                hover_color=ACCENT_HOVER,
                border_color=BORDER_INPUT,
                text_color=TEXT_PRIMARY,
                font=ctk.CTkFont(family="Segoe UI", size=12),
                checkbox_width=18,
                checkbox_height=18,
            )
            pad_bottom = 12 if idx == len(tweaks) else 8
            cb.grid(row=idx, column=0, sticky="w", padx=14, pady=(2, pad_bottom))

    def _build_target_card(self, parent: ctk.CTkFrame, row: int) -> None:
        card = self._create_card(parent, "Target Output", row=row, pady=(0, 0))

        ctk.CTkLabel(
            card,
            text="Deployment Destination",
            font=ctk.CTkFont(family="Segoe UI", size=12),
            text_color=TEXT_PRIMARY,
        ).grid(row=1, column=0, sticky="w", padx=14, pady=(2, 4))

        dest_row = ctk.CTkFrame(card, fg_color="transparent")
        dest_row.grid(row=2, column=0, sticky="ew", padx=14, pady=(0, 8))
        dest_row.grid_columnconfigure(0, weight=1)

        self.target_menu = ctk.CTkOptionMenu(
            dest_row,
            values=[LOCAL_FOLDER_OPTION],
            variable=self.target_option_var,
            fg_color=BG_INPUT,
            button_color=BTN_SECONDARY,
            button_hover_color=BTN_SECONDARY_HOVER,
            dropdown_fg_color=BG_CARD,
            dropdown_hover_color=BTN_SECONDARY,
            text_color=TEXT_PRIMARY,
            height=34,
            command=self._on_target_changed,
        )
        self.target_menu.grid(row=0, column=0, sticky="ew", padx=(0, 6))

        self.refresh_btn = ctk.CTkButton(
            dest_row,
            text="Refresh",
            width=76,
            height=34,
            fg_color=BTN_SECONDARY,
            hover_color=BTN_SECONDARY_HOVER,
            text_color=TEXT_PRIMARY,
            command=lambda: self._refresh_drives(initial=False),
        )
        self.refresh_btn.grid(row=0, column=1)

        self.folder_row = ctk.CTkFrame(card, fg_color="transparent")
        self.folder_row.grid(row=3, column=0, sticky="ew", padx=14, pady=(0, 8))
        self.folder_row.grid_columnconfigure(0, weight=1)

        self.folder_entry = ctk.CTkEntry(
            self.folder_row,
            textvariable=self.local_folder_var,
            placeholder_text="Select export folder...",
            fg_color=BG_INPUT,
            border_color=BORDER_INPUT,
            text_color=TEXT_PRIMARY,
            height=34,
        )
        self.folder_entry.grid(row=0, column=0, sticky="ew", padx=(0, 6))

        self.browse_btn = ctk.CTkButton(
            self.folder_row,
            text="Browse...",
            width=76,
            height=34,
            fg_color=BTN_SECONDARY,
            hover_color=BTN_SECONDARY_HOVER,
            text_color=TEXT_PRIMARY,
            command=self._browse_folder,
        )
        self.browse_btn.grid(row=0, column=1)

        self.target_hint_label = ctk.CTkLabel(
            card,
            text="",
            font=ctk.CTkFont(family="Segoe UI", size=11),
            text_color=TEXT_MUTED,
            justify="left",
            wraplength=390,
        )
        self.target_hint_label.grid(row=4, column=0, sticky="w", padx=14, pady=(0, 12))

    def _build_action_and_log(self) -> None:
        bottom = ctk.CTkFrame(self, fg_color="transparent")
        bottom.grid(row=2, column=0, sticky="nsew", padx=20, pady=(2, 16))
        bottom.grid_columnconfigure(0, weight=1)

        action_row = ctk.CTkFrame(bottom, fg_color="transparent")
        action_row.grid(row=0, column=0, sticky="ew", pady=(0, 10))
        action_row.grid_columnconfigure(0, weight=1)

        self.generate_btn = ctk.CTkButton(
            action_row,
            text="Perform Lobotomy (Generate Kit)",
            height=42,
            font=ctk.CTkFont(family="Segoe UI", size=14, weight="bold"),
            fg_color=ACCENT,
            hover_color=ACCENT_HOVER,
            text_color="#091313",
            corner_radius=8,
            command=self._on_generate_clicked,
        )
        self.generate_btn.grid(row=0, column=0, sticky="ew", padx=(0, 8))

        ctk.CTkButton(
            action_row,
            text="Clear Log",
            width=86,
            height=42,
            fg_color=BTN_SECONDARY,
            hover_color=BTN_SECONDARY_HOVER,
            text_color=TEXT_MUTED,
            corner_radius=8,
            command=self._clear_log,
        ).grid(row=0, column=1)

        log_card = ctk.CTkFrame(
            bottom,
            fg_color=BG_LOG,
            border_width=1,
            border_color=BORDER_SUBTLE,
            corner_radius=10,
        )
        log_card.grid(row=1, column=0, sticky="ew")
        log_card.grid_columnconfigure(0, weight=1)

        ctk.CTkLabel(
            log_card,
            text="STATUS LOG",
            font=ctk.CTkFont(family="Segoe UI", size=10, weight="bold"),
            text_color=TEXT_MUTED,
        ).grid(row=0, column=0, sticky="w", padx=12, pady=(8, 2))

        self.log_box = ctk.CTkTextbox(
            log_card,
            height=138,
            fg_color=BG_LOG,
            text_color=TEXT_PRIMARY,
            font=ctk.CTkFont(family="Consolas", size=12),
            border_width=0,
            wrap="word",
        )
        self.log_box.grid(row=1, column=0, sticky="ew", padx=8, pady=(0, 8))
        self.log_box.configure(state="disabled")

    # ------------------------------------------------------------------
    # Event Handlers & Helpers
    # ------------------------------------------------------------------
    def _log(self, message: str, level: str = "INFO") -> None:
        timestamp = datetime.now().strftime("%H:%M:%S")
        line = f"[{timestamp}] [{level}] {message}\n"
        self.log_box.configure(state="normal")
        self.log_box.insert("end", line)
        self.log_box.see("end")
        self.log_box.configure(state="disabled")

    def _clear_log(self) -> None:
        self.log_box.configure(state="normal")
        self.log_box.delete("1.0", "end")
        self.log_box.configure(state="disabled")

    def _toggle_password_visibility(self) -> None:
        self._password_visible = not self._password_visible
        self.password_entry.configure(show="" if self._password_visible else "*")
        self.pw_toggle_btn.configure(text="Hide" if self._password_visible else "Show")

    def _on_launcher_changed(self, value: str) -> None:
        is_desktop = value == ConsoleLauncher.DESKTOP.value
        if is_desktop:
            self.shell_replacement_var.set(False)
            self.shell_replace_switch.configure(state="disabled")
        else:
            self.shell_replace_switch.configure(state="normal")
        self._update_shell_hint()

    def _update_shell_hint(self) -> None:
        launcher = self.launcher_var.get()
        if launcher == ConsoleLauncher.DESKTOP.value:
            text = "Standard Windows 11 desktop (explorer.exe) will be preserved."
        elif self.shell_replacement_var.get():
            text = (
                f"Winlogon Shell will be set directly to {launcher}. "
                "explorer.exe will not load automatically on boot."
            )
        else:
            text = (
                f"Autostart only: explorer.exe stays as shell and {launcher} "
                "launches automatically at logon."
            )
        self.shell_hint_label.configure(text=text)

    def _on_target_changed(self, value: str) -> None:
        is_local = value == LOCAL_FOLDER_OPTION
        state = "normal" if is_local else "disabled"
        self.folder_entry.configure(state=state)
        self.browse_btn.configure(state=state)

        if is_local:
            self.target_hint_label.configure(
                text=(
                    "Exports autounattend.xml and console-setup.ps1 to a local folder, "
                    "ready to pack into a secondary kit.iso for VirtualBox testing."
                )
            )
        else:
            drive = self._verified_drives.get(value)
            if drive:
                self.target_hint_label.configure(
                    text=(
                        f"Verified Windows 11 installation USB at {drive.root} "
                        f"({drive.free_gb:.1f} GB free of {drive.total_gb:.1f} GB)."
                    )
                )

    def _browse_folder(self) -> None:
        chosen = filedialog.askdirectory(
            title="Select LobotomyOS Kit Export Folder",
            initialdir=self.local_folder_var.get() or str(Path.cwd()),
        )
        if chosen:
            self.local_folder_var.set(chosen)
            self._log(f"Selected local export folder: {chosen}")

    def _refresh_drives(self, initial: bool = False) -> None:
        verified, unverified = detect_windows_install_usbs()
        self._verified_drives = {drive.display_name: drive for drive in verified}

        options = list(self._verified_drives.keys()) + [LOCAL_FOLDER_OPTION]
        self.target_menu.configure(values=options)

        current = self.target_option_var.get()
        if current not in options:
            default_selection = options[0] if verified else LOCAL_FOLDER_OPTION
            self.target_option_var.set(default_selection)

        self._on_target_changed(self.target_option_var.get())

        if initial:
            self._log(f"{APP_TITLE} v{APP_VERSION} ready.")
        if verified:
            self._log(
                f"Detected {len(verified)} verified Windows 11 installation USB drive(s): "
                + ", ".join(str(d.root) for d in verified),
                level="SUCCESS",
            )
        else:
            detail = (
                f" ({len(unverified)} other removable drive(s) lacked sources\\install.wim or .esd)"
                if unverified
                else ""
            )
            self._log(
                f"No verified Windows 11 USB drives detected{detail}. Local folder export ready."
            )

    def _collect_config(self) -> LobotomyConfig:
        return LobotomyConfig(
            username=self.username_var.get(),
            password=self.password_var.get(),
            auto_login=self.auto_login_var.get(),
            launcher=ConsoleLauncher(self.launcher_var.get()),
            shell_replacement=self.shell_replacement_var.get(),
            remove_bloatware=self.remove_bloat_var.get(),
            disable_telemetry=self.disable_telemetry_var.get(),
            disable_gamedvr=self.disable_gamedvr_var.get(),
            high_performance_power=self.high_perf_power_var.get(),
            bypass_tpm_checks=self.bypass_tpm_var.get(),
            emergency_fallback=self.emergency_fallback_var.get(),
        )

    def _resolve_target_dir(self) -> Path | None:
        selected = self.target_option_var.get()
        if selected == LOCAL_FOLDER_OPTION:
            raw_path = self.local_folder_var.get().strip()
            if not raw_path:
                self._log("Please choose a valid local export folder.", level="ERROR")
                messagebox.showerror(APP_TITLE, "Please choose a local export folder.")
                return None
            return Path(raw_path)

        drive = self._verified_drives.get(selected)
        if drive is None or not drive.root.exists():
            self._log(
                "Selected USB drive is no longer available. Click Refresh and try again.",
                level="ERROR",
            )
            messagebox.showerror(
                APP_TITLE,
                "The selected USB drive is no longer mounted. Click Refresh and try again.",
            )
            return None
        return drive.root

    def _on_generate_clicked(self) -> None:
        config = self._collect_config()
        errors = validate_config(config)
        if errors:
            for err in errors:
                self._log(f"Validation error: {err}", level="ERROR")
            messagebox.showerror(
                f"{APP_TITLE} — Invalid Configuration",
                "Please fix the following issues before generating the kit:\n\n• "
                + "\n• ".join(errors),
            )
            return

        target_dir = self._resolve_target_dir()
        if target_dir is None:
            return

        self.generate_btn.configure(state="disabled")
        try:
            self._log("Generating autounattend.xml...")
            xml_content = generate_autounattend_xml(config)

            self._log("Generating console-setup.ps1...")
            ps_content = generate_console_setup_ps1(config)

            self._log(f"Writing deployment kit to {target_dir} ...")
            result = write_deployment_kit(target_dir, xml_content, ps_content)

            self._log(
                f"Wrote {result.autounattend_path} ({result.autounattend_bytes:,} bytes)",
                level="SUCCESS",
            )
            self._log(
                f"Wrote {result.console_setup_path} ({result.console_setup_bytes:,} bytes)",
                level="SUCCESS",
            )
            shell_summary = (
                f"{config.launcher.value} [Winlogon Shell Replacement]"
                if config.effective_shell_replacement()
                else f"{config.launcher.value} [Autostart / Standard]"
            )
            self._log(
                f"Kit complete! User='{config.username}', Shell='{shell_summary}', "
                f"EmergencyFallback={'ON' if config.emergency_fallback else 'OFF'}.",
                level="SUCCESS",
            )
            messagebox.showinfo(
                f"{APP_TITLE} — Kit Generated",
                f"Deployment kit successfully generated in:\n{result.target_dir}\n\n"
                f"• autounattend.xml ({result.autounattend_bytes:,} bytes)\n"
                f"• console-setup.ps1 ({result.console_setup_bytes:,} bytes)",
            )
        except Exception as exc:
            self._log(f"Generation failed: {exc}", level="ERROR")
            messagebox.showerror(f"{APP_TITLE} — Error", f"Failed to generate kit:\n\n{exc}")
        finally:
            self.generate_btn.configure(state="normal")


def main() -> None:
    """Launch the LobotomyOS desktop application."""
    app = LobotomyOSApp()
    app.mainloop()


if __name__ == "__main__":
    main()
