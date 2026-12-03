//! Minimalist dark-mode `eframe`/`egui` desktop GUI for LobotomyOS.
//!
//! Keeps all XML/PowerShell/ISO generation, validation, preset I/O, and drive
//! detection strictly inside the core library modules.

use chrono::Local;
use eframe::egui::{
    self, Align, Color32, ComboBox, CornerRadius, FontId, Frame, Layout, Margin, RichText,
    ScrollArea, Stroke, TextEdit, Vec2, Visuals,
};
use lobotomy_os::config::{validate_config, ConsoleLauncher, LobotomyConfig};
use lobotomy_os::drive_utils::{detect_windows_install_usbs, write_deployment_kit, DetectedDrive};
use lobotomy_os::iso_builder::write_kit_iso;
use lobotomy_os::preset::{load_preset, save_preset};
use lobotomy_os::ps_generator::generate_console_setup_ps1;
use lobotomy_os::xml_generator::generate_autounattend_xml;
use lobotomy_os::{APP_TITLE, APP_VERSION};
use std::path::PathBuf;

// Minimalist dark palette
const BG_WINDOW: Color32 = Color32::from_rgb(14, 17, 22); // #0E1116
const BG_CARD: Color32 = Color32::from_rgb(22, 27, 34); // #161B22
const BG_INPUT: Color32 = Color32::from_rgb(13, 17, 23); // #0D1117
const BG_LOG: Color32 = Color32::from_rgb(11, 14, 20); // #0B0E14
const BORDER_SUBTLE: Color32 = Color32::from_rgb(38, 44, 54); // #262C36
const BORDER_INPUT: Color32 = Color32::from_rgb(48, 54, 61); // #30363D
const TEXT_PRIMARY: Color32 = Color32::from_rgb(230, 237, 243); // #E6EDF3
const TEXT_MUTED: Color32 = Color32::from_rgb(139, 148, 158); // #8B949E
const ACCENT: Color32 = Color32::from_rgb(46, 160, 156); // #2EA09C
const ACCENT_TEXT: Color32 = Color32::from_rgb(9, 19, 19); // #091313
const BTN_SECONDARY: Color32 = Color32::from_rgb(33, 38, 45); // #21262D
const COLOR_SUCCESS: Color32 = Color32::from_rgb(63, 185, 80); // #3FB950
const COLOR_WARN: Color32 = Color32::from_rgb(210, 153, 34); // #D29922
const COLOR_ERROR: Color32 = Color32::from_rgb(248, 81, 73); // #F85149

#[derive(Debug, Clone, PartialEq, Eq)]
enum OutputTarget {
    UsbDrive(usize),
    LocalFolder,
    KitIso,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogLevel {
    Info,
    Success,
    Warn,
    Error,
}

impl LogLevel {
    const fn tag(self) -> &'static str {
        match self {
            LogLevel::Info => "INFO",
            LogLevel::Success => "SUCCESS",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
        }
    }

    const fn color(self) -> Color32 {
        match self {
            LogLevel::Info => TEXT_PRIMARY,
            LogLevel::Success => COLOR_SUCCESS,
            LogLevel::Warn => COLOR_WARN,
            LogLevel::Error => COLOR_ERROR,
        }
    }
}

struct LogEntry {
    timestamp: String,
    level: LogLevel,
    message: String,
}

struct StatusBanner {
    is_error: bool,
    title: String,
    detail: String,
}

pub struct LobotomyApp {
    config: LobotomyConfig,
    password_visible: bool,
    verified_drives: Vec<DetectedDrive>,
    target: OutputTarget,
    local_folder: String,
    iso_output_path: String,
    logs: Vec<LogEntry>,
    banner: Option<StatusBanner>,
    scroll_log_to_bottom: bool,
}

impl LobotomyApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_dark_theme(&cc.egui_ctx);

        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let default_folder = cwd.join("lobotomy-kit").to_string_lossy().into_owned();
        let default_iso = cwd.join("kit.iso").to_string_lossy().into_owned();

        let mut app = Self {
            config: LobotomyConfig::default(),
            password_visible: false,
            verified_drives: Vec::new(),
            target: OutputTarget::LocalFolder,
            local_folder: default_folder,
            iso_output_path: default_iso,
            logs: Vec::new(),
            banner: None,
            scroll_log_to_bottom: false,
        };

        app.refresh_drives(true);
        app
    }

    fn log(&mut self, level: LogLevel, message: impl Into<String>) {
        let timestamp = Local::now().format("%H:%M:%S").to_string();
        self.logs.push(LogEntry {
            timestamp,
            level,
            message: message.into(),
        });
        self.scroll_log_to_bottom = true;
    }

    fn refresh_drives(&mut self, initial: bool) {
        let (verified, unverified) = detect_windows_install_usbs();
        self.verified_drives = verified;

        if initial {
            self.log(LogLevel::Info, format!("{APP_TITLE} v{APP_VERSION} ready."));
        }

        // Preserve user choice if still valid; otherwise prefer verified USB or Local Folder.
        match self.target {
            OutputTarget::UsbDrive(idx) if idx >= self.verified_drives.len() => {
                self.target = if !self.verified_drives.is_empty() {
                    OutputTarget::UsbDrive(0)
                } else {
                    OutputTarget::LocalFolder
                };
            }
            OutputTarget::LocalFolder if initial && !self.verified_drives.is_empty() => {
                self.target = OutputTarget::UsbDrive(0);
            }
            _ => {}
        }

        if !self.verified_drives.is_empty() {
            let roots: Vec<String> = self
                .verified_drives
                .iter()
                .map(|d| d.root.display().to_string())
                .collect();
            self.log(
                LogLevel::Success,
                format!(
                    "Detected {} verified Windows 11 installation USB drive(s): {}",
                    self.verified_drives.len(),
                    roots.join(", ")
                ),
            );
        } else {
            let detail = if unverified.is_empty() {
                String::new()
            } else {
                format!(
                    " ({} other removable drive(s) lacked sources\\install.wim or .esd)",
                    unverified.len()
                )
            };
            self.log(
                LogLevel::Info,
                format!(
                    "No verified Windows 11 USB drives detected{detail}. Local folder & kit.iso export ready."
                ),
            );
        }
    }

    fn load_preset_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Load LobotomyOS Preset")
            .add_filter("LobotomyOS Preset (JSON)", &["json"])
            .pick_file()
        {
            match load_preset(&path) {
                Ok(mut loaded) => {
                    if loaded.launcher == ConsoleLauncher::Desktop {
                        loaded.shell_replacement = false;
                    }
                    let errors = validate_config(&loaded);
                    self.config = loaded;
                    if errors.is_empty() {
                        self.log(
                            LogLevel::Success,
                            format!("Loaded preset from {}", path.display()),
                        );
                        self.banner = Some(StatusBanner {
                            is_error: false,
                            title: "Preset Loaded".to_string(),
                            detail: format!("Applied configuration from {}", path.display()),
                        });
                    } else {
                        self.log(
                            LogLevel::Warn,
                            format!(
                                "Loaded preset from {} with validation warnings: {}",
                                path.display(),
                                errors.join("; ")
                            ),
                        );
                    }
                }
                Err(err) => {
                    self.log(LogLevel::Error, format!("Failed to load preset: {err}"));
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "Failed to Load Preset".to_string(),
                        detail: err.to_string(),
                    });
                }
            }
        }
    }

    fn save_preset_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Save LobotomyOS Preset (Password Excluded)")
            .set_file_name("lobotomy-preset.json")
            .add_filter("LobotomyOS Preset (JSON)", &["json"])
            .save_file()
        {
            match save_preset(&path, &self.config, false) {
                Ok(()) => {
                    self.log(
                        LogLevel::Success,
                        format!(
                            "Saved preset to {} (password omitted for safety).",
                            path.display()
                        ),
                    );
                    self.banner = Some(StatusBanner {
                        is_error: false,
                        title: "Preset Saved".to_string(),
                        detail: format!(
                            "Saved configuration to {} (password excluded by default).",
                            path.display()
                        ),
                    });
                }
                Err(err) => {
                    self.log(LogLevel::Error, format!("Failed to save preset: {err}"));
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "Failed to Save Preset".to_string(),
                        detail: err.to_string(),
                    });
                }
            }
        }
    }

    fn on_generate_clicked(&mut self) {
        self.banner = None;
        let errors = validate_config(&self.config);
        if !errors.is_empty() {
            for err in &errors {
                self.log(LogLevel::Error, format!("Validation error: {err}"));
            }
            self.banner = Some(StatusBanner {
                is_error: true,
                title: "Invalid Configuration".to_string(),
                detail: errors.join("\n"),
            });
            return;
        }

        self.log(LogLevel::Info, "Generating autounattend.xml...");
        let xml_content = match generate_autounattend_xml(&self.config) {
            Ok(xml) => xml,
            Err(err) => {
                self.log(LogLevel::Error, format!("XML generation failed: {err}"));
                self.banner = Some(StatusBanner {
                    is_error: true,
                    title: "XML Generation Failed".to_string(),
                    detail: err.to_string(),
                });
                return;
            }
        };

        self.log(LogLevel::Info, "Generating console-setup.ps1...");
        let ps_content = match generate_console_setup_ps1(&self.config) {
            Ok(ps) => ps,
            Err(err) => {
                self.log(
                    LogLevel::Error,
                    format!("PowerShell generation failed: {err}"),
                );
                self.banner = Some(StatusBanner {
                    is_error: true,
                    title: "Script Generation Failed".to_string(),
                    detail: err.to_string(),
                });
                return;
            }
        };

        let shell_summary = if self.config.effective_shell_replacement() {
            format!("{} [Winlogon Shell Replacement]", self.config.launcher)
        } else {
            format!("{} [Autostart / Standard]", self.config.launcher)
        };

        match self.target {
            OutputTarget::UsbDrive(idx) => {
                let Some(drive) = self.verified_drives.get(idx).cloned() else {
                    let msg =
                        "Selected USB drive is no longer available. Click Refresh and try again.";
                    self.log(LogLevel::Error, msg);
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "USB Drive Unavailable".to_string(),
                        detail: msg.to_string(),
                    });
                    return;
                };
                if !drive.root.exists() {
                    let msg =
                        "Selected USB drive is no longer mounted. Click Refresh and try again.";
                    self.log(LogLevel::Error, msg);
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "USB Drive Unmounted".to_string(),
                        detail: msg.to_string(),
                    });
                    return;
                }
                self.write_folder_kit(drive.root, &xml_content, &ps_content, &shell_summary);
            }
            OutputTarget::LocalFolder => {
                let trimmed = self.local_folder.trim();
                if trimmed.is_empty() {
                    let msg = "Please choose a valid local export folder.";
                    self.log(LogLevel::Error, msg);
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "Missing Export Folder".to_string(),
                        detail: msg.to_string(),
                    });
                    return;
                }
                self.write_folder_kit(
                    PathBuf::from(trimmed),
                    &xml_content,
                    &ps_content,
                    &shell_summary,
                );
            }
            OutputTarget::KitIso => {
                let trimmed = self.iso_output_path.trim();
                if trimmed.is_empty() {
                    let msg = "Please choose a destination path for kit.iso.";
                    self.log(LogLevel::Error, msg);
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "Missing ISO Path".to_string(),
                        detail: msg.to_string(),
                    });
                    return;
                }
                let mut iso_path = PathBuf::from(trimmed);
                if iso_path.extension().is_none() {
                    iso_path.set_extension("iso");
                    self.iso_output_path = iso_path.to_string_lossy().into_owned();
                }

                self.log(
                    LogLevel::Info,
                    format!(
                        "Building ISO 9660 + Joliet image at {} ...",
                        iso_path.display()
                    ),
                );
                match write_kit_iso(&iso_path, &xml_content, &ps_content) {
                    Ok(res) => {
                        self.log(
                            LogLevel::Success,
                            format!(
                                "Built {} ({} bytes, {} sectors; autounattend.xml={}B, console-setup.ps1={}B)",
                                res.iso_path.display(),
                                res.total_bytes,
                                res.total_sectors,
                                res.autounattend_bytes,
                                res.console_setup_bytes
                            ),
                        );
                        self.log(
                            LogLevel::Success,
                            format!(
                                "Kit ISO complete! User='{}', Shell='{}', EmergencyFallback={}.",
                                self.config.username,
                                shell_summary,
                                if self.config.emergency_fallback {
                                    "ON"
                                } else {
                                    "OFF"
                                }
                            ),
                        );
                        self.banner = Some(StatusBanner {
                            is_error: false,
                            title: "VirtualBox kit.iso Created".to_string(),
                            detail: format!(
                                "{} ({} bytes) — attach as a second optical drive alongside your official Windows 11 ISO.",
                                res.iso_path.display(),
                                res.total_bytes
                            ),
                        });
                    }
                    Err(err) => {
                        self.log(LogLevel::Error, format!("ISO build failed: {err}"));
                        self.banner = Some(StatusBanner {
                            is_error: true,
                            title: "ISO Build Failed".to_string(),
                            detail: err.to_string(),
                        });
                    }
                }
            }
        }
    }

    fn write_folder_kit(
        &mut self,
        target_dir: PathBuf,
        xml_content: &str,
        ps_content: &str,
        shell_summary: &str,
    ) {
        self.log(
            LogLevel::Info,
            format!("Writing deployment kit to {} ...", target_dir.display()),
        );
        match write_deployment_kit(&target_dir, xml_content, ps_content) {
            Ok(res) => {
                self.log(
                    LogLevel::Success,
                    format!(
                        "Wrote {} ({} bytes)",
                        res.autounattend_path.display(),
                        res.autounattend_bytes
                    ),
                );
                self.log(
                    LogLevel::Success,
                    format!(
                        "Wrote {} ({} bytes)",
                        res.console_setup_path.display(),
                        res.console_setup_bytes
                    ),
                );
                self.log(
                    LogLevel::Success,
                    format!(
                        "Kit complete! User='{}', Shell='{}', EmergencyFallback={}.",
                        self.config.username,
                        shell_summary,
                        if self.config.emergency_fallback {
                            "ON"
                        } else {
                            "OFF"
                        }
                    ),
                );
                self.banner = Some(StatusBanner {
                    is_error: false,
                    title: "Deployment Kit Generated".to_string(),
                    detail: format!(
                        "Saved autounattend.xml ({} bytes) and console-setup.ps1 ({} bytes) to {}",
                        res.autounattend_bytes,
                        res.console_setup_bytes,
                        res.target_dir.display()
                    ),
                });
            }
            Err(err) => {
                self.log(LogLevel::Error, format!("Generation failed: {err}"));
                self.banner = Some(StatusBanner {
                    is_error: true,
                    title: "Generation Failed".to_string(),
                    detail: err.to_string(),
                });
            }
        }
    }

    fn target_display_label(&self) -> String {
        match self.target {
            OutputTarget::UsbDrive(idx) => self
                .verified_drives
                .get(idx)
                .map(|d| d.display_name())
                .unwrap_or_else(|| "Export to Local Folder".to_string()),
            OutputTarget::LocalFolder => {
                "Export to Local Folder (autounattend.xml + ps1)".to_string()
            }
            OutputTarget::KitIso => "Build VirtualBox kit.iso (ISO 9660 + Joliet)".to_string(),
        }
    }

    fn render_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(APP_TITLE)
                    .size(22.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(format!(
                    "v{APP_VERSION}  •  Windows 11 Console Deployment Kit Builder"
                ))
                .size(12.0)
                .color(TEXT_MUTED),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if secondary_button(ui, "Save Preset...").clicked() {
                    self.save_preset_dialog();
                }
                if secondary_button(ui, "Load Preset...").clicked() {
                    self.load_preset_dialog();
                }
            });
        });

        ui.label(
            RichText::new("Official Windows 11 Media Only  •  No ISO Bundling  •  MIT Open-Source")
                .size(11.0)
                .color(TEXT_MUTED),
        );
    }

    fn render_account_card(&mut self, ui: &mut egui::Ui) {
        card_frame(ui, "ACCOUNT & BOOT", |ui| {
            ui.label(
                RichText::new("Local Username")
                    .size(12.0)
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(2.0);
            ui.add(
                TextEdit::singleline(&mut self.config.username)
                    .desired_width(f32::INFINITY)
                    .hint_text("e.g. Console")
                    .margin(Margin::symmetric(8, 6)),
            );

            ui.add_space(8.0);
            ui.label(
                RichText::new("Password (optional — leave blank for passwordless console boot)")
                    .size(12.0)
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                let avail = (ui.available_width() - 68.0).max(100.0);
                ui.add_sized(
                    [avail, 28.0],
                    TextEdit::singleline(&mut self.config.password)
                        .password(!self.password_visible)
                        .hint_text("Optional password")
                        .margin(Margin::symmetric(8, 6)),
                );
                let toggle_label = if self.password_visible {
                    "Hide"
                } else {
                    "Show"
                };
                if ui
                    .add_sized(
                        [60.0, 28.0],
                        egui::Button::new(RichText::new(toggle_label).color(TEXT_PRIMARY))
                            .fill(BTN_SECONDARY),
                    )
                    .clicked()
                {
                    self.password_visible = !self.password_visible;
                }
            });

            ui.add_space(8.0);
            ui.checkbox(
                &mut self.config.auto_login,
                RichText::new("Enable Auto-Login on Boot")
                    .size(12.0)
                    .color(TEXT_PRIMARY),
            );
        });
    }

    fn render_shell_card(&mut self, ui: &mut egui::Ui) {
        card_frame(ui, "CONSOLE SHELL", |ui| {
            ui.label(
                RichText::new("Primary Launcher")
                    .size(12.0)
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(2.0);

            let prev_launcher = self.config.launcher;
            ComboBox::from_id_salt("launcher_combo")
                .width(ui.available_width())
                .selected_text(self.config.launcher.label())
                .show_ui(ui, |ui| {
                    for &launcher in ConsoleLauncher::ALL {
                        ui.selectable_value(&mut self.config.launcher, launcher, launcher.label());
                    }
                });

            if self.config.launcher != prev_launcher
                && self.config.launcher == ConsoleLauncher::Desktop
            {
                self.config.shell_replacement = false;
            }

            if self.config.launcher == ConsoleLauncher::Custom {
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Custom Executable Path (.exe)")
                        .size(12.0)
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(2.0);
                ui.add(
                    TextEdit::singleline(&mut self.config.custom_launcher_path)
                        .desired_width(f32::INFINITY)
                        .hint_text(
                            r"e.g. C:\LaunchBox\BigBox.exe or %LOCALAPPDATA%\App\launcher.exe",
                        )
                        .margin(Margin::symmetric(8, 6)),
                );

                ui.add_space(6.0);
                ui.label(
                    RichText::new("Custom Launch Arguments (optional)")
                        .size(12.0)
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(2.0);
                ui.add(
                    TextEdit::singleline(&mut self.config.custom_launcher_args)
                        .desired_width(f32::INFINITY)
                        .hint_text("e.g. --fullscreen")
                        .margin(Margin::symmetric(8, 6)),
                );
            }

            ui.add_space(8.0);
            let is_desktop = self.config.launcher == ConsoleLauncher::Desktop;
            if is_desktop {
                self.config.shell_replacement = false;
            }
            ui.add_enabled(
                !is_desktop,
                egui::Checkbox::new(
                    &mut self.config.shell_replacement,
                    RichText::new("Shell Replacement (Replace explorer.exe in Winlogon)")
                        .size(12.0)
                        .color(if is_desktop { TEXT_MUTED } else { TEXT_PRIMARY }),
                ),
            );

            ui.add_space(4.0);
            let hint = if is_desktop {
                "Standard Windows 11 desktop (explorer.exe) will be preserved.".to_string()
            } else if self.config.shell_replacement {
                format!(
                    "Winlogon Shell will be set directly to {} after verifying the executable exists on disk (always emits C:\\LobotomyOS\\restore-desktop.ps1).",
                    self.config.launcher
                )
            } else {
                format!(
                    "Autostart only: explorer.exe stays as shell and {} launches automatically at logon.",
                    self.config.launcher
                )
            };
            ui.label(RichText::new(hint).size(11.0).color(TEXT_MUTED));
        });
    }

    fn render_fallback_card(&mut self, ui: &mut egui::Ui) {
        card_frame(ui, "EMERGENCY FALLBACK", |ui| {
            ui.checkbox(
                &mut self.config.emergency_fallback,
                RichText::new("Include Ctrl+Alt+Shift+E Desktop Recovery Hotkey")
                    .size(12.0)
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Installs a zero-polling Win32 hotkey listener via an AtLogOn Scheduled Task that launches explorer.exe on demand if the console shell crashes.",
                )
                .size(11.0)
                .color(TEXT_MUTED),
            );
        });
    }

    fn render_tweaks_card(&mut self, ui: &mut egui::Ui) {
        card_frame(ui, "DEBLOAT & GAMING TWEAKS", |ui| {
            let tweaks: [(&mut bool, &str); 5] = [
                (
                    &mut self.config.remove_bloatware,
                    "Remove preinstalled bloatware (Teams, Widgets, Copilot, Xbox overlay bloat)",
                ),
                (
                    &mut self.config.disable_telemetry,
                    "Disable Windows Telemetry, DiagTrack & Ads",
                ),
                (
                    &mut self.config.disable_gamedvr,
                    "Disable GameDVR & background apps",
                ),
                (
                    &mut self.config.high_performance_power,
                    "Set Power Plan to High Performance",
                ),
                (
                    &mut self.config.bypass_tpm_checks,
                    "Bypass Windows 11 TPM / RAM / SecureBoot checks (optional)",
                ),
            ];

            for (idx, (flag, label)) in tweaks.into_iter().enumerate() {
                ui.checkbox(flag, RichText::new(label).size(12.0).color(TEXT_PRIMARY));
                if idx < 4 {
                    ui.add_space(4.0);
                }
            }
        });
    }

    fn render_target_card(&mut self, ui: &mut egui::Ui) {
        card_frame(ui, "TARGET OUTPUT", |ui| {
            ui.label(
                RichText::new("Deployment Destination")
                    .size(12.0)
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(2.0);

            ui.horizontal(|ui| {
                let combo_w = (ui.available_width() - 80.0).max(120.0);
                let selected_label = self.target_display_label();
                ComboBox::from_id_salt("target_combo")
                    .width(combo_w)
                    .selected_text(selected_label)
                    .show_ui(ui, |ui| {
                        for (idx, drive) in self.verified_drives.iter().enumerate() {
                            ui.selectable_value(
                                &mut self.target,
                                OutputTarget::UsbDrive(idx),
                                drive.display_name(),
                            );
                        }
                        ui.selectable_value(
                            &mut self.target,
                            OutputTarget::LocalFolder,
                            "Export to Local Folder (autounattend.xml + ps1)",
                        );
                        ui.selectable_value(
                            &mut self.target,
                            OutputTarget::KitIso,
                            "Build VirtualBox kit.iso (ISO 9660 + Joliet)",
                        );
                    });

                if ui
                    .add_sized(
                        [72.0, 26.0],
                        egui::Button::new(RichText::new("Refresh").color(TEXT_PRIMARY))
                            .fill(BTN_SECONDARY),
                    )
                    .clicked()
                {
                    self.refresh_drives(false);
                }
            });

            ui.add_space(8.0);
            match self.target {
                OutputTarget::LocalFolder => {
                    ui.horizontal(|ui| {
                        let avail = (ui.available_width() - 80.0).max(100.0);
                        ui.add_sized(
                            [avail, 28.0],
                            TextEdit::singleline(&mut self.local_folder)
                                .hint_text("Select export folder...")
                                .margin(Margin::symmetric(8, 6)),
                        );
                        if ui
                            .add_sized(
                                [72.0, 28.0],
                                egui::Button::new(RichText::new("Browse...").color(TEXT_PRIMARY))
                                    .fill(BTN_SECONDARY),
                            )
                            .clicked()
                        {
                            if let Some(folder) = rfd::FileDialog::new()
                                .set_title("Select LobotomyOS Kit Export Folder")
                                .pick_folder()
                            {
                                self.local_folder = folder.to_string_lossy().into_owned();
                                self.log(
                                    LogLevel::Info,
                                    format!("Selected local export folder: {}", self.local_folder),
                                );
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Writes autounattend.xml (UTF-8) and console-setup.ps1 (UTF-8 BOM) directly to a local folder.",
                        )
                        .size(11.0)
                        .color(TEXT_MUTED),
                    );
                }
                OutputTarget::KitIso => {
                    ui.horizontal(|ui| {
                        let avail = (ui.available_width() - 80.0).max(100.0);
                        ui.add_sized(
                            [avail, 28.0],
                            TextEdit::singleline(&mut self.iso_output_path)
                                .hint_text("Select output kit.iso path...")
                                .margin(Margin::symmetric(8, 6)),
                        );
                        if ui
                            .add_sized(
                                [72.0, 28.0],
                                egui::Button::new(RichText::new("Save As...").color(TEXT_PRIMARY))
                                    .fill(BTN_SECONDARY),
                            )
                            .clicked()
                        {
                            if let Some(file) = rfd::FileDialog::new()
                                .set_title("Save VirtualBox kit.iso")
                                .set_file_name("kit.iso")
                                .add_filter("ISO 9660 Disk Image", &["iso"])
                                .save_file()
                            {
                                self.iso_output_path = file.to_string_lossy().into_owned();
                                self.log(
                                    LogLevel::Info,
                                    format!(
                                        "Selected kit.iso output path: {}",
                                        self.iso_output_path
                                    ),
                                );
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Builds a pure-Rust ISO 9660 + Joliet kit.iso directly — attach as a second optical drive in VirtualBox alongside your official Windows 11 ISO.",
                        )
                        .size(11.0)
                        .color(TEXT_MUTED),
                    );
                }
                OutputTarget::UsbDrive(idx) => {
                    if let Some(drive) = self.verified_drives.get(idx) {
                        ui.label(
                            RichText::new(format!(
                                "Verified Windows 11 installation USB at {} ({:.1} GB free of {:.1} GB). Files will be written to the USB root.",
                                drive.root.display(),
                                drive.free_gb,
                                drive.total_gb
                            ))
                            .size(11.0)
                            .color(COLOR_SUCCESS),
                        );
                    }
                }
            }
        });
    }

    fn render_banner(&mut self, ui: &mut egui::Ui) {
        let mut dismiss = false;
        if let Some(banner) = &self.banner {
            let accent = if banner.is_error {
                COLOR_ERROR
            } else {
                COLOR_SUCCESS
            };
            let bg = if banner.is_error {
                Color32::from_rgb(38, 18, 22)
            } else {
                Color32::from_rgb(16, 36, 26)
            };

            Frame::new()
                .fill(bg)
                .stroke(Stroke::new(1.0_f32, accent))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&banner.title).strong().color(accent));
                            ui.label(RichText::new(&banner.detail).size(11.5).color(TEXT_PRIMARY));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Dismiss").clicked() {
                                dismiss = true;
                            }
                        });
                    });
                });
            ui.add_space(8.0);
        }
        if dismiss {
            self.banner = None;
        }
    }

    fn render_action_and_log(&mut self, ui: &mut egui::Ui) {
        self.render_banner(ui);

        let cta_label = match self.target {
            OutputTarget::KitIso => "Perform Lobotomy (Build kit.iso)",
            _ => "Perform Lobotomy (Generate Kit)",
        };

        ui.horizontal(|ui| {
            let primary_w = (ui.available_width() - 96.0).max(200.0);
            let cta = egui::Button::new(
                RichText::new(cta_label)
                    .size(14.0)
                    .strong()
                    .color(ACCENT_TEXT),
            )
            .fill(ACCENT)
            .corner_radius(CornerRadius::same(8));

            if ui.add_sized([primary_w, 40.0], cta).clicked() {
                self.on_generate_clicked();
            }

            if ui
                .add_sized(
                    [88.0, 40.0],
                    egui::Button::new(RichText::new("Clear Log").color(TEXT_MUTED))
                        .fill(BTN_SECONDARY)
                        .corner_radius(CornerRadius::same(8)),
                )
                .clicked()
            {
                self.logs.clear();
            }
        });

        ui.add_space(8.0);

        Frame::new()
            .fill(BG_LOG)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.label(
                    RichText::new("STATUS LOG")
                        .size(10.0)
                        .strong()
                        .color(TEXT_MUTED),
                );
                ui.add_space(4.0);

                let scroll = ScrollArea::vertical()
                    .id_salt("status_log_scroll")
                    .max_height(130.0)
                    .min_scrolled_height(110.0)
                    .auto_shrink([false, false]);

                scroll.show(ui, |ui| {
                    for entry in &self.logs {
                        ui.label(
                            RichText::new(format!(
                                "[{}] [{}] {}",
                                entry.timestamp,
                                entry.level.tag(),
                                entry.message
                            ))
                            .font(FontId::monospace(11.5))
                            .color(entry.level.color()),
                        );
                    }
                    if self.scroll_log_to_bottom {
                        ui.scroll_to_cursor(Some(Align::BOTTOM));
                        self.scroll_log_to_bottom = false;
                    }
                });
            });
    }
}

impl eframe::App for LobotomyApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_WINDOW).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                self.render_header(ui);
                ui.add_space(10.0);

                ScrollArea::vertical()
                    .id_salt("main_content_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.columns(2, |cols| {
                            cols[0].spacing_mut().item_spacing = Vec2::new(8.0, 10.0);
                            self.render_account_card(&mut cols[0]);
                            self.render_shell_card(&mut cols[0]);
                            self.render_fallback_card(&mut cols[0]);

                            cols[1].spacing_mut().item_spacing = Vec2::new(8.0, 10.0);
                            self.render_tweaks_card(&mut cols[1]);
                            self.render_target_card(&mut cols[1]);
                        });

                        ui.add_space(12.0);
                        self.render_action_and_log(ui);
                    });
            });
    }
}

fn card_frame(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(11.0).strong().color(ACCENT));
            ui.add_space(6.0);
            add_contents(ui);
        });
}

fn secondary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(TEXT_PRIMARY))
            .fill(BTN_SECONDARY)
            .corner_radius(CornerRadius::same(6)),
    )
}

fn apply_dark_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_WINDOW;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_TEXT);
    visuals.widgets.inactive.bg_fill = BG_INPUT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_INPUT);
    visuals.widgets.hovered.bg_fill = BTN_SECONDARY;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    ctx.set_visuals(visuals);
}
