//! Minimalist dark-mode `eframe`/`egui` desktop GUI for LobotomyOS.
//!
//! Designed for both beginners and power users:
//! - Essential options (Account, Launcher, Target Output / Direct USB Flash) are visible immediately.
//! - Power-user settings (Shell Replacement, Debloat/Tweaks, TPM Bypass, Recovery Hotkey, Presets)
//!   are cleanly tucked inside a collapsed "Advanced Options" section.
//! - Every selectable option has a hoverable info icon (`i`) with a concise plain-English tooltip,
//!   and recommended defaults are clearly marked `(Recommended)`.

use chrono::Local;
use eframe::egui::{
    self, Align, Align2, Color32, ComboBox, CornerRadius, FontId, Frame, Layout, Margin,
    ProgressBar, RichText, ScrollArea, Sense, Stroke, TextEdit, Vec2, Visuals,
};
use lobotomy_os::config::{
    validate_config, ConsoleLauncher, KeyboardLayout, LobotomyConfig, WindowsLanguage,
};
use lobotomy_os::drive_utils::{
    check_windows_installer_media, clean_path_input, detect_removable_drives, write_deployment_kit,
    DetectedDrive,
};
use lobotomy_os::iso_builder::write_kit_iso;
use lobotomy_os::preset::{apply_loaded_preset, load_preset, save_preset};
use lobotomy_os::ps_generator::generate_console_setup_ps1;
use lobotomy_os::usb_flasher::{
    drive_letter_from_root, start_usb_flash_job, validate_flash_request, FlashUpdate,
    UsbFlashRequest,
};
use lobotomy_os::xml_generator::generate_autounattend_xml;
use lobotomy_os::{APP_TITLE, APP_VERSION};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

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
const COLOR_DANGER_BTN: Color32 = Color32::from_rgb(194, 52, 48);
const OFFICIAL_WIN11_ISO_URL: &str = "https://www.microsoft.com/software-download/windows11";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputMode {
    FlashIsoToUsb,
    ExistingWindowsUsb,
    VirtualBoxKitIso,
    LocalFolder,
}

impl OutputMode {
    const ALL: &'static [OutputMode] = &[
        OutputMode::FlashIsoToUsb,
        OutputMode::ExistingWindowsUsb,
        OutputMode::VirtualBoxKitIso,
        OutputMode::LocalFolder,
    ];

    const fn label(self) -> &'static str {
        match self {
            OutputMode::FlashIsoToUsb => "Flash Windows 11 ISO + Kit to USB (Recommended)",
            OutputMode::ExistingWindowsUsb => "Add Kit to Existing Windows 11 USB",
            OutputMode::VirtualBoxKitIso => "Build VirtualBox kit.iso (VM Testing)",
            OutputMode::LocalFolder => "Export to Local Folder",
        }
    }

    const fn tooltip(self) -> &'static str {
        match self {
            OutputMode::FlashIsoToUsb => {
                "Formats a USB stick as bootable UEFI FAT32, flashes your official Windows 11 ISO (auto-splitting >4 GB install.wim), and installs LobotomyOS — no Rufus needed."
            }
            OutputMode::ExistingWindowsUsb => {
                "Writes autounattend.xml and console-setup.ps1 onto a USB drive that already has official Windows 11 installation files."
            }
            OutputMode::VirtualBoxKitIso => {
                "Builds a tiny ISO 9660 + Joliet kit.iso to attach alongside your official Windows 11 ISO in VirtualBox for safe VM testing."
            }
            OutputMode::LocalFolder => {
                "Exports autounattend.xml and console-setup.ps1 into a local folder on this PC."
            }
        }
    }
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

struct PendingFlashConfirmation {
    expected_drive: DetectedDrive,
    drive_display: String,
    iso_display: String,
    request: UsbFlashRequest,
    username: String,
    shell_summary: String,
    emergency_fallback: bool,
}

struct ActiveFlashJob {
    rx: Receiver<FlashUpdate>,
    percent: u8,
    status_text: String,
    username: String,
    shell_summary: String,
    emergency_fallback: bool,
}

pub struct LobotomyApp {
    config: LobotomyConfig,
    password_visible: bool,

    // Removable USB state
    all_removable_drives: Vec<DetectedDrive>,
    verified_drives: Vec<DetectedDrive>,
    selected_flash_usb_idx: usize,
    selected_verified_usb_idx: usize,

    // Output mode & paths
    output_mode: OutputMode,
    windows_iso_path: String,
    local_folder: String,
    iso_output_path: String,

    // Async USB flashing state & safety confirmation dialog
    pending_flash_confirm: Option<PendingFlashConfirmation>,
    active_flash: Option<ActiveFlashJob>,

    // Logging & status feedback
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
            all_removable_drives: Vec::new(),
            verified_drives: Vec::new(),
            selected_flash_usb_idx: 0,
            selected_verified_usb_idx: 0,
            output_mode: OutputMode::FlashIsoToUsb,
            windows_iso_path: String::new(),
            local_folder: default_folder,
            iso_output_path: default_iso,
            pending_flash_confirm: None,
            active_flash: None,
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
        let prev_flash_root = self
            .all_removable_drives
            .get(self.selected_flash_usb_idx)
            .map(|d| d.root.clone());
        let prev_verified_root = self
            .verified_drives
            .get(self.selected_verified_usb_idx)
            .map(|d| d.root.clone());

        let all = detect_removable_drives();
        let verified: Vec<DetectedDrive> = all
            .iter()
            .filter(|d| d.is_windows_installer())
            .cloned()
            .collect();

        self.all_removable_drives = all;
        self.verified_drives = verified;

        self.selected_flash_usb_idx = prev_flash_root
            .as_ref()
            .and_then(|root| {
                self.all_removable_drives
                    .iter()
                    .position(|d| &d.root == root)
            })
            .unwrap_or(0);
        self.selected_verified_usb_idx = prev_verified_root
            .as_ref()
            .and_then(|root| self.verified_drives.iter().position(|d| &d.root == root))
            .unwrap_or(0);

        if initial {
            self.log(LogLevel::Info, format!("{APP_TITLE} v{APP_VERSION} ready."));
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
                    "Detected {} removable USB drive(s) ({} already verified Windows 11 installer: {}).",
                    self.all_removable_drives.len(),
                    self.verified_drives.len(),
                    roots.join(", ")
                ),
            );
        } else if !self.all_removable_drives.is_empty() {
            let roots: Vec<String> = self
                .all_removable_drives
                .iter()
                .map(|d| d.flash_display_name())
                .collect();
            self.log(
                LogLevel::Info,
                format!(
                    "Detected {} removable USB stick(s) ready for direct ISO flashing: {}",
                    self.all_removable_drives.len(),
                    roots.join(", ")
                ),
            );
        } else {
            self.log(
                LogLevel::Info,
                "No removable USB drives detected. Plug in a USB stick and click Refresh, or build a VirtualBox kit.iso.",
            );
        }
    }

    /// Re-scan removable drives and confirm `expected` is still the same volume, so a USB stick
    /// swapped after the last refresh is never erased based on stale details.
    fn verify_flash_target_unchanged(&mut self, expected: &DetectedDrive) -> bool {
        let unchanged = detect_removable_drives()
            .iter()
            .any(|d| d.same_volume_as(expected));
        if !unchanged {
            let msg = format!(
                "The USB drive at {} changed or was removed since the drive list was refreshed. Check the selected drive and try again.",
                expected.root.display()
            );
            self.log(LogLevel::Error, msg.clone());
            self.banner = Some(StatusBanner {
                is_error: true,
                title: "USB Drive Changed".to_string(),
                detail: msg,
            });
            self.refresh_drives(false);
        }
        unchanged
    }

    fn poll_active_flash(&mut self) {
        let mut finished_outcome: Option<(Result<String, String>, String, String, bool)> = None;
        let mut new_logs: Vec<(LogLevel, String)> = Vec::new();

        if let Some(job) = self.active_flash.as_mut() {
            loop {
                match job.rx.try_recv() {
                    Ok(FlashUpdate::Progress { percent, message }) => {
                        job.percent = percent;
                        job.status_text = message.clone();
                        new_logs.push((LogLevel::Info, format!("[{percent}%] {message}")));
                    }
                    Ok(FlashUpdate::Log(msg)) => {
                        new_logs.push((LogLevel::Info, msg));
                    }
                    Ok(FlashUpdate::Finished(res)) => {
                        finished_outcome = Some((
                            res,
                            job.username.clone(),
                            job.shell_summary.clone(),
                            job.emergency_fallback,
                        ));
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished_outcome = Some((
                            Err("USB flash background task terminated unexpectedly.".to_string()),
                            job.username.clone(),
                            job.shell_summary.clone(),
                            job.emergency_fallback,
                        ));
                        break;
                    }
                }
            }
        }

        for (lvl, msg) in new_logs {
            self.log(lvl, msg);
        }

        if let Some((outcome, username, shell_summary, emergency_fallback)) = finished_outcome {
            self.active_flash = None;
            match outcome {
                Ok(usb_root) => {
                    self.log(
                        LogLevel::Success,
                        format!(
                            "Bootable Windows 11 + LobotomyOS USB ready at {usb_root}! User='{username}', Shell='{shell_summary}', EmergencyFallback={}.",
                            if emergency_fallback { "ON" } else { "OFF" }
                        ),
                    );
                    self.banner = Some(StatusBanner {
                        is_error: false,
                        title: "Bootable Windows 11 USB Ready!".to_string(),
                        detail: format!(
                            "Flashed Windows 11 + LobotomyOS kit onto {usb_root}. Plug it into your console PC and boot from USB."
                        ),
                    });
                    self.refresh_drives(false);
                }
                Err(err) => {
                    self.log(LogLevel::Error, format!("USB flash failed: {err}"));
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "USB Flash Failed".to_string(),
                        detail: err,
                    });
                }
            }
        }
    }

    fn load_preset_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Load LobotomyOS Preset")
            .add_filter("LobotomyOS Preset (JSON)", &["json"])
            .pick_file()
        {
            match load_preset(&path) {
                Ok(loaded) => {
                    let (merged, kept_password) = apply_loaded_preset(&self.config, loaded);
                    let errors = validate_config(&merged);
                    self.config = merged;
                    if kept_password {
                        self.log(
                            LogLevel::Info,
                            "Preset has no saved password; kept the password you already entered.",
                        );
                    }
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
                        self.banner = Some(StatusBanner {
                            is_error: true,
                            title: "Preset Loaded with Validation Warnings".to_string(),
                            detail: errors.join("\n"),
                        });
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
        if self.active_flash.is_some() {
            return;
        }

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

        match self.output_mode {
            OutputMode::FlashIsoToUsb => {
                let Some(drive) = self
                    .all_removable_drives
                    .get(self.selected_flash_usb_idx)
                    .cloned()
                else {
                    let msg = "No removable USB drive selected. Plug in an 8 GB+ USB stick and click Refresh.";
                    self.log(LogLevel::Error, msg);
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "No USB Drive Detected".to_string(),
                        detail: msg.to_string(),
                    });
                    return;
                };

                let Some(letter) = drive_letter_from_root(&drive.root) else {
                    let msg = format!(
                        "Could not read drive letter from selected USB path: {}",
                        drive.root.display()
                    );
                    self.log(LogLevel::Error, msg.clone());
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "Invalid USB Drive".to_string(),
                        detail: msg,
                    });
                    return;
                };

                if !self.verify_flash_target_unchanged(&drive) {
                    return;
                }

                let iso_path = PathBuf::from(clean_path_input(&self.windows_iso_path));
                let req = UsbFlashRequest {
                    iso_path: iso_path.clone(),
                    target_drive_letter: letter,
                    expected_volume_serial: drive.volume_serial,
                    xml_content,
                    ps_content,
                };

                if let Err(err) = validate_flash_request(&req) {
                    self.log(LogLevel::Error, format!("Flash validation error: {err}"));
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "Cannot Flash USB".to_string(),
                        detail: err.to_string(),
                    });
                    return;
                }

                let iso_display = iso_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| iso_path.display().to_string());

                // Show explicit confirmation modal before erasing the USB stick.
                self.pending_flash_confirm = Some(PendingFlashConfirmation {
                    drive_display: drive.flash_display_name(),
                    expected_drive: drive,
                    iso_display,
                    request: req,
                    username: self.config.username.clone(),
                    shell_summary,
                    emergency_fallback: self.config.emergency_fallback,
                });
            }
            OutputMode::ExistingWindowsUsb => {
                let Some(drive) = self
                    .verified_drives
                    .get(self.selected_verified_usb_idx)
                    .cloned()
                else {
                    let msg = "No verified Windows 11 installation USB detected. Use 'Flash Windows 11 ISO + Kit to USB' to create one directly.";
                    self.log(LogLevel::Error, msg);
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "No Verified Windows 11 USB".to_string(),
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
                    self.refresh_drives(false);
                    return;
                }
                if check_windows_installer_media(&drive.root).is_none() {
                    let msg = format!(
                        "Drive {} no longer contains verified Windows 11 installation media (sources\\install.wim, install.esd, or install.swm). Refreshed drive list.",
                        drive.root.display()
                    );
                    self.log(LogLevel::Error, msg.clone());
                    self.banner = Some(StatusBanner {
                        is_error: true,
                        title: "USB Drive Not Verified".to_string(),
                        detail: msg,
                    });
                    self.refresh_drives(false);
                    return;
                }
                self.write_folder_kit(drive.root, &xml_content, &ps_content, &shell_summary);
            }
            OutputMode::LocalFolder => {
                let trimmed = clean_path_input(&self.local_folder);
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
            OutputMode::VirtualBoxKitIso => {
                let trimmed = clean_path_input(&self.iso_output_path);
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
                                "Kit ISO complete! User='{}', Shell='{shell_summary}', EmergencyFallback={}.",
                                self.config.username,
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

    fn start_confirmed_flash(&mut self, ctx: &egui::Context, pending: PendingFlashConfirmation) {
        // The stick could have been swapped while the confirmation dialog was open.
        if !self.verify_flash_target_unchanged(&pending.expected_drive) {
            return;
        }

        self.log(
            LogLevel::Info,
            format!(
                "Starting direct USB flash of '{}' onto {} ...",
                pending.iso_display, pending.drive_display
            ),
        );

        let repaint_ctx = ctx.clone();
        let wake = Box::new(move || repaint_ctx.request_repaint());

        match start_usb_flash_job(pending.request, Some(wake)) {
            Ok(rx) => {
                self.active_flash = Some(ActiveFlashJob {
                    rx,
                    percent: 2,
                    status_text: "Requesting Administrator permission (UAC)...".to_string(),
                    username: pending.username,
                    shell_summary: pending.shell_summary,
                    emergency_fallback: pending.emergency_fallback,
                });
            }
            Err(err) => {
                self.log(LogLevel::Error, format!("Failed to start USB flash: {err}"));
                self.banner = Some(StatusBanner {
                    is_error: true,
                    title: "USB Flash Error".to_string(),
                    detail: err.to_string(),
                });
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
                        "Kit complete! User='{}', Shell='{shell_summary}', EmergencyFallback={}.",
                        self.config.username,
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
        });

        ui.label(
            RichText::new(
                "Official Windows 11 Media Only  •  Direct USB Flash (No Rufus Needed)  •  MIT Open-Source",
            )
            .size(11.0)
            .color(TEXT_MUTED),
        );
    }

    fn render_account_card(&mut self, ui: &mut egui::Ui) {
        card_frame(ui, "1. ACCOUNT, LANGUAGE & KEYBOARD", |ui| {
            label_with_info(
                ui,
                "Local Username",
                "Name of the offline Windows account created on your console PC (no Microsoft Account required).",
            );
            ui.add_space(2.0);
            ui.add(
                TextEdit::singleline(&mut self.config.username)
                    .desired_width(f32::INFINITY)
                    .hint_text("e.g. Console")
                    .margin(Margin::symmetric(8, 6)),
            );

            ui.add_space(8.0);
            label_with_info(
                ui,
                "Password (optional)",
                "Leave blank for a passwordless console boot straight into your game library.",
            );
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                let avail = (ui.available_width() - 68.0).max(100.0);
                ui.add_sized(
                    [avail, 28.0],
                    TextEdit::singleline(&mut self.config.password)
                        .password(!self.password_visible)
                        .hint_text("Leave blank for passwordless boot")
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
            checkbox_with_info(
                ui,
                &mut self.config.auto_login,
                "Enable Auto-Login on Boot (Recommended)",
                "Automatically signs into your account when turning on the PC so you never need a keyboard to log in.",
                true,
            );

            ui.add_space(8.0);
            label_with_info(
                ui,
                "Windows ISO Language",
                "Must match the language of your downloaded Windows 11 ISO (e.g., en-US for an English ISO). Configured once here so Windows Setup and OOBE skip all language prompts.",
            );
            ui.add_space(2.0);
            ComboBox::from_id_salt("windows_language_combo")
                .width(ui.available_width())
                .selected_text(self.config.windows_language.label())
                .show_ui(ui, |ui| {
                    for &lang in WindowsLanguage::ALL {
                        ui.selectable_value(&mut self.config.windows_language, lang, lang.label());
                    }
                });

            ui.add_space(6.0);
            label_with_info(
                ui,
                "Region & Keyboard Layout",
                "Sets your regional format and keyboard layout once (for example, Germany QWERTZ with an English ISO) so neither Windows Setup nor OOBE asks again.",
            );
            ui.add_space(2.0);
            ComboBox::from_id_salt("keyboard_layout_combo")
                .width(ui.available_width())
                .selected_text(self.config.keyboard_layout.label())
                .show_ui(ui, |ui| {
                    for &kb in KeyboardLayout::ALL {
                        ui.selectable_value(&mut self.config.keyboard_layout, kb, kb.label());
                    }
                });
        });
    }

    fn render_launcher_card(&mut self, ui: &mut egui::Ui) {
        card_frame(ui, "2. CONSOLE LAUNCHER", |ui| {
            label_with_info(
                ui,
                "Primary Gaming Interface",
                "The fullscreen controller-friendly interface that launches automatically when your console boots.",
            );
            ui.add_space(2.0);

            ComboBox::from_id_salt("launcher_combo")
                .width(ui.available_width())
                .selected_text(launcher_display_label(self.config.launcher))
                .show_ui(ui, |ui| {
                    for &launcher in ConsoleLauncher::ALL {
                        ui.horizontal(|ui| {
                            let resp = ui.selectable_value(
                                &mut self.config.launcher,
                                launcher,
                                launcher_display_label(launcher),
                            );
                            let tip = launcher_tooltip(launcher);
                            resp.on_hover_text(tip);
                            info_icon(ui, tip);
                        });
                    }
                });

            ui.add_space(4.0);
            ui.label(
                RichText::new(launcher_tooltip(self.config.launcher))
                    .size(11.0)
                    .color(TEXT_MUTED),
            );

            if self.config.launcher == ConsoleLauncher::Custom {
                ui.add_space(8.0);
                label_with_info(
                    ui,
                    "Custom Executable Path (.exe)",
                    "Absolute Windows path to your custom launcher executable (supports %LOCALAPPDATA%, %ProgramFiles%, etc.).",
                );
                ui.add_space(2.0);
                let path_edit = ui.add(
                    TextEdit::singleline(&mut self.config.custom_launcher_path)
                        .desired_width(f32::INFINITY)
                        .hint_text(r"e.g. C:\LaunchBox\BigBox.exe")
                        .margin(Margin::symmetric(8, 6)),
                );
                // Strip the quotes Explorer's "Copy as path" adds once a fully quoted path is pasted.
                let path = &self.config.custom_launcher_path;
                if path_edit.changed()
                    && path.len() > 1
                    && path.starts_with('"')
                    && path.ends_with('"')
                {
                    self.config.custom_launcher_path = clean_path_input(path).to_string();
                }

                ui.add_space(6.0);
                label_with_info(
                    ui,
                    "Custom Launch Arguments (optional)",
                    "Optional command-line flags passed to your custom launcher (e.g. --fullscreen).",
                );
                ui.add_space(2.0);
                ui.add(
                    TextEdit::singleline(&mut self.config.custom_launcher_args)
                        .desired_width(f32::INFINITY)
                        .hint_text("e.g. --fullscreen")
                        .margin(Margin::symmetric(8, 6)),
                );
            }
        });
    }

    fn render_target_card(&mut self, ui: &mut egui::Ui) {
        let busy = self.active_flash.is_some();

        card_frame(ui, "3. TARGET OUTPUT & USB FLASHER", |ui| {
            label_with_info(
                ui,
                "Installation Method",
                "Choose whether to flash a fresh Windows 11 USB directly here, add LobotomyOS to an existing Windows USB, or create a VirtualBox kit.iso.",
            );
            ui.add_space(2.0);

            ui.add_enabled_ui(!busy, |ui| {
                ComboBox::from_id_salt("output_mode_combo")
                    .width(ui.available_width())
                    .selected_text(self.output_mode.label())
                    .show_ui(ui, |ui| {
                        for &mode in OutputMode::ALL {
                            ui.horizontal(|ui| {
                                let resp =
                                    ui.selectable_value(&mut self.output_mode, mode, mode.label());
                                let tip = mode.tooltip();
                                resp.on_hover_text(tip);
                                info_icon(ui, tip);
                            });
                        }
                    });
            });

            ui.add_space(8.0);

            match self.output_mode {
                OutputMode::FlashIsoToUsb => {
                    ui.horizontal(|ui| {
                        label_with_info(
                            ui,
                            "Official Windows 11 ISO",
                            "Select an official Windows 11 .iso downloaded from Microsoft. LobotomyOS never modifies the ISO file itself.",
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Get official Windows 11 ISO (Microsoft) ->")
                                            .size(11.0)
                                            .color(ACCENT),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(
                                    "Opens Microsoft's official Windows 11 download page in your browser. Scroll to 'Download Windows 11 Disk Image (ISO) for x64 devices'.",
                                )
                                .clicked()
                            {
                                ui.ctx()
                                    .open_url(egui::OpenUrl::new_tab(OFFICIAL_WIN11_ISO_URL));
                                self.log(
                                    LogLevel::Info,
                                    "Opened Microsoft's official Windows 11 ISO download page.",
                                );
                            }
                        });
                    });
                    ui.add_space(2.0);
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.horizontal(|ui| {
                            let avail = (ui.available_width() - 96.0).max(100.0);
                            ui.add_sized(
                                [avail, 28.0],
                                TextEdit::singleline(&mut self.windows_iso_path)
                                    .hint_text("Select official Windows 11 .iso...")
                                    .margin(Margin::symmetric(8, 6)),
                            );
                            if ui
                                .add_sized(
                                    [88.0, 28.0],
                                    egui::Button::new(
                                        RichText::new("Browse ISO...").color(TEXT_PRIMARY),
                                    )
                                    .fill(BTN_SECONDARY),
                                )
                                .clicked()
                            {
                                if let Some(file) = rfd::FileDialog::new()
                                    .set_title("Select Official Windows 11 ISO")
                                    .add_filter("Windows Disk Image (ISO)", &["iso"])
                                    .pick_file()
                                {
                                    self.windows_iso_path = file.to_string_lossy().into_owned();
                                    self.log(
                                        LogLevel::Info,
                                        format!(
                                            "Selected Windows 11 ISO: {}",
                                            self.windows_iso_path
                                        ),
                                    );
                                }
                            }
                        });
                    });

                    ui.add_space(8.0);
                    label_with_info(
                        ui,
                        "Target USB Stick (8 GB+ required)",
                        "Warning: The selected USB stick will be erased and formatted as a bootable UEFI FAT32 Windows 11 installer (auto-splits >4 GB install.wim so Secure Boot stays enabled).",
                    );
                    ui.add_space(2.0);
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.horizontal(|ui| {
                            let combo_w = (ui.available_width() - 80.0).max(120.0);
                            let selected_label = self
                                .all_removable_drives
                                .get(self.selected_flash_usb_idx)
                                .map(|d| d.flash_display_name())
                                .unwrap_or_else(|| "No removable USB sticks detected".to_string());

                            ComboBox::from_id_salt("flash_usb_combo")
                                .width(combo_w)
                                .selected_text(selected_label)
                                .show_ui(ui, |ui| {
                                    for (idx, drive) in self.all_removable_drives.iter().enumerate()
                                    {
                                        ui.selectable_value(
                                            &mut self.selected_flash_usb_idx,
                                            idx,
                                            drive.flash_display_name(),
                                        );
                                    }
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
                    });

                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "No Rufus needed: mounts your official ISO, formats the USB as UEFI FAT32, splits install.wim if >4 GB, and installs LobotomyOS automatically.",
                        )
                        .size(11.0)
                        .color(TEXT_MUTED),
                    );
                }
                OutputMode::ExistingWindowsUsb => {
                    label_with_info(
                        ui,
                        "Verified Windows 11 USB Drive",
                        "Shows removable USB drives that already contain sources\\install.wim, install.esd, or install.swm.",
                    );
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        let combo_w = (ui.available_width() - 80.0).max(120.0);
                        let selected_label = self
                            .verified_drives
                            .get(self.selected_verified_usb_idx)
                            .map(|d| d.display_name())
                            .unwrap_or_else(|| "No verified Windows 11 USB detected".to_string());

                        ComboBox::from_id_salt("verified_usb_combo")
                            .width(combo_w)
                            .selected_text(selected_label)
                            .show_ui(ui, |ui| {
                                for (idx, drive) in self.verified_drives.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut self.selected_verified_usb_idx,
                                        idx,
                                        drive.display_name(),
                                    );
                                }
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

                    ui.add_space(6.0);
                    if let Some(drive) = self.verified_drives.get(self.selected_verified_usb_idx) {
                        ui.label(
                            RichText::new(format!(
                                "Ready: {} ({:.1} GB free of {:.1} GB). Existing files are kept; only autounattend.xml and console-setup.ps1 are added.",
                                drive.root.display(),
                                drive.free_gb,
                                drive.total_gb
                            ))
                            .size(11.0)
                            .color(COLOR_SUCCESS),
                        );
                    } else {
                        ui.label(
                            RichText::new(
                                "Tip: Have a blank USB stick? Switch Installation Method to 'Flash Windows 11 ISO + Kit to USB (Recommended)' above.",
                            )
                            .size(11.0)
                            .color(TEXT_MUTED),
                        );
                    }
                }
                OutputMode::VirtualBoxKitIso => {
                    ui.horizontal(|ui| {
                        label_with_info(
                            ui,
                            "Output kit.iso Path",
                            "Where to save the small VirtualBox kit.iso image containing autounattend.xml and console-setup.ps1.",
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Get official Windows 11 ISO (Microsoft) ->")
                                            .size(11.0)
                                            .color(ACCENT),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(
                                    "Opens Microsoft's official Windows 11 download page in your browser. Scroll to 'Download Windows 11 Disk Image (ISO) for x64 devices'.",
                                )
                                .clicked()
                            {
                                ui.ctx()
                                    .open_url(egui::OpenUrl::new_tab(OFFICIAL_WIN11_ISO_URL));
                                self.log(
                                    LogLevel::Info,
                                    "Opened Microsoft's official Windows 11 ISO download page.",
                                );
                            }
                        });
                    });
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        let avail = (ui.available_width() - 84.0).max(100.0);
                        ui.add_sized(
                            [avail, 28.0],
                            TextEdit::singleline(&mut self.iso_output_path)
                                .hint_text("Select output kit.iso path...")
                                .margin(Margin::symmetric(8, 6)),
                        );
                        if ui
                            .add_sized(
                                [76.0, 28.0],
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
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Attach kit.iso as a second optical drive in VirtualBox alongside your official Windows 11 ISO (check 'Skip Unattended Installation').",
                        )
                        .size(11.0)
                        .color(TEXT_MUTED),
                    );
                }
                OutputMode::LocalFolder => {
                    label_with_info(
                        ui,
                        "Export Folder",
                        "Local folder where autounattend.xml (UTF-8) and console-setup.ps1 (UTF-8 BOM) will be saved.",
                    );
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        let avail = (ui.available_width() - 84.0).max(100.0);
                        ui.add_sized(
                            [avail, 28.0],
                            TextEdit::singleline(&mut self.local_folder)
                                .hint_text("Select export folder...")
                                .margin(Margin::symmetric(8, 6)),
                        );
                        if ui
                            .add_sized(
                                [76.0, 28.0],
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
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Writes autounattend.xml and console-setup.ps1 directly to a local folder for inspection or manual deployment.",
                        )
                        .size(11.0)
                        .color(TEXT_MUTED),
                    );
                }
            }
        });
    }

    fn render_advanced_section(&mut self, ui: &mut egui::Ui) {
        Frame::new()
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                egui::CollapsingHeader::new(
                    RichText::new(
                        "Advanced Options  (Shell Replacement, Debloat Tweaks, TPM Bypass, Recovery Hotkey & Presets)",
                    )
                    .size(12.0)
                    .strong()
                    .color(TEXT_PRIMARY),
                )
                .id_salt("advanced_options_section")
                .default_open(false)
                .show(ui, |ui| {
                    ui.add_space(8.0);
                    ui.columns(2, |cols| {
                        // Left advanced column: Shell, Emergency Fallback & Presets
                        cols[0].label(
                            RichText::new("SHELL & RECOVERY")
                                .size(10.5)
                                .strong()
                                .color(ACCENT),
                        );
                        cols[0].add_space(4.0);

                        let is_desktop = self.config.launcher == ConsoleLauncher::Desktop;
                        let mut desktop_unchecked = false;
                        let shell_checked = if is_desktop {
                            &mut desktop_unchecked
                        } else {
                            &mut self.config.shell_replacement
                        };
                        checkbox_with_info(
                            &mut cols[0],
                            shell_checked,
                            "Replace explorer.exe Shell in Winlogon (Recommended)",
                            "Boots straight into your game launcher instead of loading the Windows taskbar/desktop. Verifies the launcher exists first and always writes C:\\LobotomyOS\\restore-desktop.cmd to undo it.",
                            !is_desktop,
                        );

                        cols[0].add_space(6.0);
                        checkbox_with_info(
                            &mut cols[0],
                            &mut self.config.emergency_fallback,
                            "Ctrl+Alt+Shift+E Desktop Recovery Hotkey (Recommended)",
                            "Installs a lightweight background hotkey listener that opens the normal Windows desktop (explorer.exe) whenever you press Ctrl+Alt+Shift+E.",
                            true,
                        );

                        cols[0].add_space(12.0);
                        cols[0].label(
                            RichText::new("CONFIGURATION PRESETS")
                                .size(10.5)
                                .strong()
                                .color(ACCENT),
                        );
                        cols[0].add_space(6.0);
                        cols[0].horizontal(|ui| {
                            if secondary_button(ui, "Load Preset...").clicked() {
                                self.load_preset_dialog();
                            }
                            info_icon(
                                ui,
                                "Import a saved LobotomyOS JSON configuration file.",
                            );
                            ui.add_space(8.0);
                            if secondary_button(ui, "Save Preset...").clicked() {
                                self.save_preset_dialog();
                            }
                            info_icon(
                                ui,
                                "Export your current settings to JSON for reuse or sharing (your password is automatically excluded for safety).",
                            );
                        });

                        // Right advanced column: Debloat & Gaming Tweaks
                        cols[1].label(
                            RichText::new("DEBLOAT & GAMING TWEAKS")
                                .size(10.5)
                                .strong()
                                .color(ACCENT),
                        );
                        cols[1].add_space(4.0);

                        checkbox_with_info(
                            &mut cols[1],
                            &mut self.config.remove_bloatware,
                            "Remove preinstalled bloatware (Recommended)",
                            "Removes Teams, Widgets, Copilot, and consumer junk while strictly preserving Microsoft Store, winget, Xbox Gaming Services, and Anti-Cheat.",
                            true,
                        );
                        cols[1].add_space(4.0);
                        checkbox_with_info(
                            &mut cols[1],
                            &mut self.config.disable_telemetry,
                            "Disable Windows Telemetry, DiagTrack & Ads (Recommended)",
                            "Disables Windows diagnostic tracking service (DiagTrack), Advertising ID, and Start Menu app suggestions.",
                            true,
                        );
                        cols[1].add_space(4.0);
                        checkbox_with_info(
                            &mut cols[1],
                            &mut self.config.disable_gamedvr,
                            "Disable GameDVR & background apps (Recommended)",
                            "Turns off Xbox Game Bar background video capture and background UWP apps to free RAM and reduce frame stutter.",
                            true,
                        );
                        cols[1].add_space(4.0);
                        checkbox_with_info(
                            &mut cols[1],
                            &mut self.config.high_performance_power,
                            "Set Power Plan to High Performance (Recommended)",
                            "Activates Windows High Performance power mode and disables AC sleep and hibernate timeouts.",
                            true,
                        );
                        cols[1].add_space(4.0);
                        checkbox_with_info(
                            &mut cols[1],
                            &mut self.config.disable_lock_screen,
                            "Disable Lock Screen & wake sign-in prompt (Recommended)",
                            "Skips the Windows lock screen and wake-from-sleep password prompt so waking your console returns straight to your games.",
                            true,
                        );
                        cols[1].add_space(4.0);
                        checkbox_with_info(
                            &mut cols[1],
                            &mut self.config.living_room_console_tweaks,
                            "Living-room console tweaks (Game Mode, HAGS, USB & Sticky Keys) (Recommended)",
                            "Enables Windows Game Mode & Hardware-Accelerated GPU Scheduling (HAGS), disables USB Selective Suspend (prevents wireless controller disconnects), turns off Sticky/Filter Keys popups, and prevents surprise Windows Update auto-reboots while signed in.",
                            true,
                        );
                        cols[1].add_space(4.0);
                        checkbox_with_info(
                            &mut cols[1],
                            &mut self.config.bypass_tpm_checks,
                            "Bypass Windows 11 TPM / RAM / SecureBoot checks",
                            "Optional LabConfig bypass for older hardware or VirtualBox test VMs that lack vTPM 2.0 or Secure Boot.",
                            true,
                        );
                    });
                });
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

        if let Some(job) = &self.active_flash {
            Frame::new()
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0_f32, ACCENT))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("Flashing USB: {}", job.status_text))
                            .size(12.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    ui.add(
                        ProgressBar::new(job.percent as f32 / 100.0)
                            .show_percentage()
                            .animate(true),
                    );
                });
            ui.add_space(8.0);
        }

        let cta_label = match self.output_mode {
            OutputMode::FlashIsoToUsb => "Flash Windows 11 USB & Perform Lobotomy",
            OutputMode::ExistingWindowsUsb => "Perform Lobotomy (Write Kit to USB)",
            OutputMode::VirtualBoxKitIso => "Perform Lobotomy (Build kit.iso)",
            OutputMode::LocalFolder => "Perform Lobotomy (Export Kit)",
        };

        let busy = self.active_flash.is_some();
        ui.horizontal(|ui| {
            let primary_w = (ui.available_width() - 96.0).max(200.0);
            let cta = egui::Button::new(
                RichText::new(if busy {
                    "Flashing USB in progress..."
                } else {
                    cta_label
                })
                .size(14.0)
                .strong()
                .color(ACCENT_TEXT),
            )
            .fill(ACCENT)
            .corner_radius(CornerRadius::same(8));

            if ui
                .add_enabled_ui(!busy, |ui| ui.add_sized([primary_w, 40.0], cta))
                .inner
                .clicked()
            {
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
                    .max_height(140.0)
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

    fn render_flash_confirmation_modal(&mut self, ctx: &egui::Context) {
        let mut action: Option<bool> = None;

        if let Some(pending) = &self.pending_flash_confirm {
            egui::Window::new("Confirm USB Erase & Flash")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .default_width(470.0)
                .max_width(470.0)
                .frame(
                    Frame::new()
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.5_f32, COLOR_ERROR))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(18)),
                )
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new("WARNING: ALL DATA ON THIS USB STICK WILL BE ERASED")
                            .size(13.0)
                            .strong()
                            .color(COLOR_ERROR),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!("Target USB Drive:  {}", pending.drive_display))
                            .size(12.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new(format!("Windows 11 ISO:    {}", pending.iso_display))
                            .size(12.0)
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(
                            "Windows will ask for Administrator permission (UAC). LobotomyOS will validate the Windows 11 ISO before erasing the USB stick, format it as bootable UEFI FAT32 (auto-splitting install.wim if >4 GB), copy Windows 11 setup files, and install autounattend.xml + console-setup.ps1.",
                        )
                        .size(11.5)
                        .color(TEXT_MUTED),
                    );
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_sized(
                                [110.0, 34.0],
                                egui::Button::new(RichText::new("Cancel").color(TEXT_PRIMARY))
                                    .fill(BTN_SECONDARY)
                                    .corner_radius(CornerRadius::same(6)),
                            )
                            .clicked()
                        {
                            action = Some(false);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add_sized(
                                    [180.0, 34.0],
                                    egui::Button::new(
                                        RichText::new("Yes, Erase USB & Flash")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(COLOR_DANGER_BTN)
                                    .corner_radius(CornerRadius::same(6)),
                                )
                                .clicked()
                            {
                                action = Some(true);
                            }
                        });
                    });
                });
        }

        if let Some(confirmed) = action {
            if let Some(pending) = self.pending_flash_confirm.take() {
                if confirmed {
                    self.start_confirmed_flash(ctx, pending);
                } else {
                    self.log(LogLevel::Info, "USB flash cancelled by user.");
                }
            }
        }
    }
}

impl eframe::App for LobotomyApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_active_flash();

        let modal_open = self.pending_flash_confirm.is_some();

        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_WINDOW).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                ui.add_enabled_ui(!modal_open, |ui| {
                    self.render_header(ui);
                    ui.add_space(10.0);

                    ScrollArea::vertical()
                        .id_salt("main_content_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.columns(2, |cols| {
                                cols[0].spacing_mut().item_spacing = Vec2::new(8.0, 10.0);
                                self.render_account_card(&mut cols[0]);
                                self.render_launcher_card(&mut cols[0]);

                                cols[1].spacing_mut().item_spacing = Vec2::new(8.0, 10.0);
                                self.render_target_card(&mut cols[1]);
                            });

                            ui.add_space(10.0);
                            self.render_advanced_section(ui);

                            ui.add_space(12.0);
                            self.render_action_and_log(ui);
                        });
                });
            });

        self.render_flash_confirmation_modal(ctx);
    }
}

fn launcher_display_label(launcher: ConsoleLauncher) -> &'static str {
    match launcher {
        ConsoleLauncher::Playnite => "Playnite Fullscreen (Recommended)",
        _ => launcher.label(),
    }
}

fn launcher_tooltip(launcher: ConsoleLauncher) -> &'static str {
    match launcher {
        ConsoleLauncher::Playnite => {
            "Open-source all-in-one game library (Steam, Epic, GOG, emulators) with a console-style fullscreen controller UI."
        }
        ConsoleLauncher::Steam => {
            "Valve's official Steam Big Picture Mode designed for TVs and game controllers."
        }
        ConsoleLauncher::RetroArch => {
            "Unified frontend for retro console emulators with a controller-friendly fullscreen menu."
        }
        ConsoleLauncher::EsDe => {
            "EmulationStation Desktop Edition frontend for curated emulation libraries (install separately from es-de.org)."
        }
        ConsoleLauncher::Custom => {
            "Boot directly into any custom Windows .exe frontend (such as LaunchBox BigBox)."
        }
        ConsoleLauncher::Desktop => {
            "Keep the normal Windows 11 desktop while still applying LobotomyOS debloat and gaming tweaks."
        }
    }
}

/// Paint a crisp, font-independent circular `i` info icon with a hover tooltip.
fn info_icon(ui: &mut egui::Ui, tooltip: &str) {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    let color = if response.hovered() {
        ACCENT
    } else {
        TEXT_MUTED
    };
    let center = rect.center();
    let painter = ui.painter();
    painter.circle_stroke(center, 6.8, Stroke::new(1.1_f32, color));
    painter.text(
        center + Vec2::new(0.0, 0.3),
        Align2::CENTER_CENTER,
        "i",
        FontId::proportional(10.5),
        color,
    );
    response.on_hover_text(tooltip);
}

fn label_with_info(ui: &mut egui::Ui, label: &str, tooltip: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(TEXT_PRIMARY));
        info_icon(ui, tooltip);
    });
}

fn checkbox_with_info(
    ui: &mut egui::Ui,
    checked: &mut bool,
    label: &str,
    tooltip: &str,
    enabled: bool,
) {
    ui.horizontal(|ui| {
        ui.add_enabled(
            enabled,
            egui::Checkbox::new(
                checked,
                RichText::new(label).size(12.0).color(if enabled {
                    TEXT_PRIMARY
                } else {
                    TEXT_MUTED
                }),
            ),
        );
        info_icon(ui, tooltip);
    });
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
