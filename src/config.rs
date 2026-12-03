//! Configuration data model and Windows input validation for LobotomyOS.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

/// Supported primary console shell launchers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConsoleLauncher {
    #[default]
    Playnite,
    Steam,
    RetroArch,
    EsDe,
    Custom,
    Desktop,
}

impl ConsoleLauncher {
    /// All supported launchers in UI display order.
    pub const ALL: &'static [ConsoleLauncher] = &[
        ConsoleLauncher::Playnite,
        ConsoleLauncher::Steam,
        ConsoleLauncher::RetroArch,
        ConsoleLauncher::EsDe,
        ConsoleLauncher::Custom,
        ConsoleLauncher::Desktop,
    ];

    /// Human-readable label shown in the GUI and PowerShell logs.
    pub const fn label(self) -> &'static str {
        match self {
            ConsoleLauncher::Playnite => "Playnite Fullscreen",
            ConsoleLauncher::Steam => "Steam Big Picture",
            ConsoleLauncher::RetroArch => "RetroArch",
            ConsoleLauncher::EsDe => "ES-DE (EmulationStation)",
            ConsoleLauncher::Custom => "Custom Executable",
            ConsoleLauncher::Desktop => "Standard Desktop",
        }
    }

    /// Optional winget package identifier and display name for automatic installation.
    pub const fn winget_package(self) -> Option<(&'static str, &'static str)> {
        match self {
            ConsoleLauncher::Playnite => Some(("Playnite.Playnite", "Playnite Game Launcher")),
            ConsoleLauncher::Steam => Some(("Valve.Steam", "Steam Client")),
            ConsoleLauncher::RetroArch => Some(("Libretro.RetroArch", "RetroArch")),
            ConsoleLauncher::EsDe | ConsoleLauncher::Custom | ConsoleLauncher::Desktop => None,
        }
    }
}

impl fmt::Display for ConsoleLauncher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Windows disallows these characters in local usernames.
const ILLEGAL_USERNAME_CHARS: &[char] = &[
    '\\', '/', '"', '[', ']', ':', '|', '<', '>', '+', '=', ';', ',', '?', '*', '@',
];

/// Windows disallows these characters inside executable file paths (besides drive `:`).
const ILLEGAL_PATH_CHARS: &[char] = &['"', '<', '>', '|', '?', '*'];

/// Reserved Windows device names and built-in account names.
const RESERVED_USERNAMES: &[&str] = &[
    "administrator",
    "guest",
    "defaultaccount",
    "wdagutilityaccount",
    "system",
    "localservice",
    "networkservice",
    "none",
    "con",
    "prn",
    "aux",
    "nul",
    "com1",
    "com2",
    "com3",
    "com4",
    "com5",
    "com6",
    "com7",
    "com8",
    "com9",
    "lpt1",
    "lpt2",
    "lpt3",
    "lpt4",
    "lpt5",
    "lpt6",
    "lpt7",
    "lpt8",
    "lpt9",
];

/// Complete user configuration for generating a LobotomyOS deployment kit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LobotomyConfig {
    pub username: String,
    pub password: String,
    pub auto_login: bool,
    pub launcher: ConsoleLauncher,
    pub custom_launcher_path: String,
    pub custom_launcher_args: String,
    pub shell_replacement: bool,
    pub remove_bloatware: bool,
    pub disable_telemetry: bool,
    pub disable_gamedvr: bool,
    pub high_performance_power: bool,
    pub disable_lock_screen: bool,
    pub living_room_console_tweaks: bool,
    pub bypass_tpm_checks: bool,
    pub emergency_fallback: bool,
}

impl Default for LobotomyConfig {
    fn default() -> Self {
        Self {
            username: "Console".to_string(),
            password: String::new(),
            auto_login: true,
            launcher: ConsoleLauncher::Playnite,
            custom_launcher_path: String::new(),
            custom_launcher_args: String::new(),
            shell_replacement: true,
            remove_bloatware: true,
            disable_telemetry: true,
            disable_gamedvr: true,
            high_performance_power: true,
            disable_lock_screen: true,
            living_room_console_tweaks: true,
            bypass_tpm_checks: false,
            emergency_fallback: true,
        }
    }
}

impl LobotomyConfig {
    /// Return `true` only when Winlogon shell replacement applies to a non-desktop launcher.
    pub fn effective_shell_replacement(&self) -> bool {
        self.shell_replacement && self.launcher != ConsoleLauncher::Desktop
    }
}

fn contains_control_char(s: &str) -> bool {
    s.chars().any(|c| {
        let code = c as u32;
        code <= 0x1F || code == 0x7F
    })
}

/// Validate a Windows local account username and return human-readable error messages.
pub fn validate_username(username: &str) -> Vec<String> {
    if username.is_empty() || username.trim().is_empty() {
        return vec!["Username is required.".to_string()];
    }

    let mut errors = Vec::new();

    if username != username.trim() {
        errors.push("Username must not start or end with spaces.".to_string());
    }

    if username.chars().count() > 20 {
        errors.push("Username must be 20 characters or fewer (Windows NetBIOS limit).".to_string());
    }

    if contains_control_char(username) {
        errors.push("Username must not contain control characters.".to_string());
    }

    let bad_chars: BTreeSet<char> = username
        .chars()
        .filter(|ch| ILLEGAL_USERNAME_CHARS.contains(ch))
        .collect();
    if !bad_chars.is_empty() {
        let joined: String = bad_chars
            .into_iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        errors.push(format!(
            "Username contains disallowed Windows characters: {joined}"
        ));
    }

    if username.chars().all(|c| c == '.' || c == ' ') {
        errors.push("Username cannot consist solely of periods or spaces.".to_string());
    }

    if username.ends_with('.') {
        errors.push("Username must not end with a period.".to_string());
    }

    let lower = username.to_ascii_lowercase();
    if RESERVED_USERNAMES.contains(&lower.as_str()) {
        errors.push(format!(
            "'{username}' is a reserved Windows account or device name."
        ));
    }

    errors
}

/// Validate an optional Windows local account password.
pub fn validate_password(password: &str) -> Vec<String> {
    let mut errors = Vec::new();
    if password.chars().count() > 127 {
        errors.push("Password must be 127 characters or fewer.".to_string());
    }
    if contains_control_char(password) {
        errors.push(
            "Password must not contain control characters (e.g., newlines or tabs).".to_string(),
        );
    }
    errors
}

fn is_valid_windows_exe_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    // Standard drive-letter path: e.g. C:\Path\App.exe or C:/Path/App.exe
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }

    // Environment-variable prefix: e.g. %LOCALAPPDATA%\App\launcher.exe
    if let Some(rest) = path.strip_prefix('%') {
        if let Some(end_idx) = rest.find('%') {
            let var_name = &rest[..end_idx];
            let after = &rest[end_idx + 1..];
            if !var_name.is_empty()
                && var_name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '(' || c == ')')
                && (after.starts_with('\\') || after.starts_with('/'))
            {
                return true;
            }
        }
    }

    false
}

/// Validate a custom Windows launcher executable path and optional arguments.
pub fn validate_custom_launcher(path: &str, args: &str) -> Vec<String> {
    let mut errors = Vec::new();

    if path.is_empty() || path.trim().is_empty() {
        errors.push(
            "Custom launcher executable path is required when Custom Executable is selected."
                .to_string(),
        );
    } else {
        if path != path.trim() {
            errors.push("Custom launcher path must not start or end with spaces.".to_string());
        }
        if path.chars().count() > 260 {
            errors.push("Custom launcher path must be 260 characters or fewer.".to_string());
        }
        if contains_control_char(path) {
            errors.push("Custom launcher path must not contain control characters.".to_string());
        }

        let bad_chars: BTreeSet<char> = path
            .chars()
            .filter(|ch| ILLEGAL_PATH_CHARS.contains(ch))
            .collect();
        if !bad_chars.is_empty() {
            let joined: String = bad_chars
                .into_iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(" ");
            errors.push(format!(
                "Custom launcher path contains disallowed characters: {joined}"
            ));
        }

        if !is_valid_windows_exe_prefix(path) {
            errors.push(
                "Custom launcher path must be an absolute Windows path (e.g. C:\\LaunchBox\\BigBox.exe or %LOCALAPPDATA%\\App\\launcher.exe)."
                    .to_string(),
            );
        }

        if !path.to_ascii_lowercase().ends_with(".exe") {
            errors.push("Custom launcher path must point to a .exe executable.".to_string());
        }
    }

    if args.chars().count() > 512 {
        errors.push("Custom launcher arguments must be 512 characters or fewer.".to_string());
    }
    if contains_control_char(args) {
        errors.push(
            "Custom launcher arguments must not contain control characters (e.g., newlines or tabs)."
                .to_string(),
        );
    }

    errors
}

/// Validate the complete `LobotomyConfig` and return all human-readable errors.
pub fn validate_config(config: &LobotomyConfig) -> Vec<String> {
    let mut errors = Vec::new();
    errors.extend(validate_username(&config.username));
    errors.extend(validate_password(&config.password));

    if config.launcher == ConsoleLauncher::Custom {
        errors.extend(validate_custom_launcher(
            &config.custom_launcher_path,
            &config.custom_launcher_args,
        ));
    }

    errors
}
