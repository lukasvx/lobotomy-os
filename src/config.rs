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

/// Supported Windows 11 installation ISO display languages (`UILanguage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WindowsLanguage {
    #[default]
    EnUs,
    DeDe,
    EnGb,
    FrFr,
    EsEs,
    ItIt,
    PtBr,
    NlNl,
    PlPl,
    SvSe,
    JaJp,
    KoKr,
    ZhCn,
}

impl WindowsLanguage {
    pub const ALL: &'static [WindowsLanguage] = &[
        WindowsLanguage::EnUs,
        WindowsLanguage::DeDe,
        WindowsLanguage::EnGb,
        WindowsLanguage::FrFr,
        WindowsLanguage::EsEs,
        WindowsLanguage::ItIt,
        WindowsLanguage::PtBr,
        WindowsLanguage::NlNl,
        WindowsLanguage::PlPl,
        WindowsLanguage::SvSe,
        WindowsLanguage::JaJp,
        WindowsLanguage::KoKr,
        WindowsLanguage::ZhCn,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            WindowsLanguage::EnUs => "English (United States) — en-US",
            WindowsLanguage::DeDe => "German (Germany) — de-DE",
            WindowsLanguage::EnGb => "English (United Kingdom) — en-GB",
            WindowsLanguage::FrFr => "French (France) — fr-FR",
            WindowsLanguage::EsEs => "Spanish (Spain) — es-ES",
            WindowsLanguage::ItIt => "Italian (Italy) — it-IT",
            WindowsLanguage::PtBr => "Portuguese (Brazil) — pt-BR",
            WindowsLanguage::NlNl => "Dutch (Netherlands) — nl-NL",
            WindowsLanguage::PlPl => "Polish (Poland) — pl-PL",
            WindowsLanguage::SvSe => "Swedish (Sweden) — sv-SE",
            WindowsLanguage::JaJp => "Japanese (Japan) — ja-JP",
            WindowsLanguage::KoKr => "Korean (Korea) — ko-KR",
            WindowsLanguage::ZhCn => "Chinese (Simplified) — zh-CN",
        }
    }

    pub const fn bcp47(self) -> &'static str {
        match self {
            WindowsLanguage::EnUs => "en-US",
            WindowsLanguage::DeDe => "de-DE",
            WindowsLanguage::EnGb => "en-GB",
            WindowsLanguage::FrFr => "fr-FR",
            WindowsLanguage::EsEs => "es-ES",
            WindowsLanguage::ItIt => "it-IT",
            WindowsLanguage::PtBr => "pt-BR",
            WindowsLanguage::NlNl => "nl-NL",
            WindowsLanguage::PlPl => "pl-PL",
            WindowsLanguage::SvSe => "sv-SE",
            WindowsLanguage::JaJp => "ja-JP",
            WindowsLanguage::KoKr => "ko-KR",
            WindowsLanguage::ZhCn => "zh-CN",
        }
    }

    /// Default input profile for the installed Windows system (includes the CJK IMEs).
    pub const fn default_input_locale(self) -> &'static str {
        match self {
            WindowsLanguage::JaJp => JA_JP_IME_PROFILE,
            WindowsLanguage::KoKr => KO_KR_IME_PROFILE,
            WindowsLanguage::ZhCn => ZH_CN_IME_PROFILE,
            _ => self.winpe_input_locale(),
        }
    }

    /// Keyboard-layout-only input locale for Windows Setup (WinPE), which is not
    /// documented to accept IME input profiles.
    pub const fn winpe_input_locale(self) -> &'static str {
        match self {
            WindowsLanguage::EnUs => "0409:00000409",
            WindowsLanguage::DeDe => "0407:00000407",
            WindowsLanguage::EnGb => "0809:00000809",
            WindowsLanguage::FrFr => "040c:0000040c",
            WindowsLanguage::EsEs => "0c0a:0000040a",
            WindowsLanguage::ItIt => "0410:00000410",
            WindowsLanguage::PtBr => "0416:00010416",
            WindowsLanguage::NlNl => "0413:00020409",
            WindowsLanguage::PlPl => "0415:00000415",
            WindowsLanguage::SvSe => "041d:0000041d",
            WindowsLanguage::JaJp => "0411:00000411",
            WindowsLanguage::KoKr => "0412:00000412",
            WindowsLanguage::ZhCn => "0804:00000804",
        }
    }
}

/// Microsoft's default CJK input profiles (language:{CLSID}{Profile GUID}), from
/// "Default input profiles (input locales) in Windows" on learn.microsoft.com.
pub const JA_JP_IME_PROFILE: &str =
    "0411:{03B5835F-F03C-411B-9CE2-AA23E1171E36}{A76C93D9-5523-4E90-AAFA-4DB112F9AC76}";
pub const KO_KR_IME_PROFILE: &str =
    "0412:{A028AE76-01B1-46C2-99C4-ACD9858AE02F}{B5FE1F02-D5F2-4445-9C03-C568F23C99A1}";
pub const ZH_CN_IME_PROFILE: &str =
    "0804:{81D4E9C9-1D3B-41BC-9E6C-4B40BF79E35E}{FA550B04-5AD7-411F-A5AC-CA038EC515D7}";

/// Supported region & keyboard layouts (can differ from the Windows ISO display language).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardLayout {
    #[default]
    MatchLanguage,
    UsQwerty,
    GermanQwertz,
    SwissGerman,
    AustrianGerman,
    UkQwerty,
    FrenchAzerty,
    Spanish,
    Italian,
    PortugueseBr,
    DutchUsIntl,
    Polish,
    Swedish,
    Japanese,
    Korean,
}

impl KeyboardLayout {
    pub const ALL: &'static [KeyboardLayout] = &[
        KeyboardLayout::MatchLanguage,
        KeyboardLayout::UsQwerty,
        KeyboardLayout::GermanQwertz,
        KeyboardLayout::SwissGerman,
        KeyboardLayout::AustrianGerman,
        KeyboardLayout::UkQwerty,
        KeyboardLayout::FrenchAzerty,
        KeyboardLayout::Spanish,
        KeyboardLayout::Italian,
        KeyboardLayout::PortugueseBr,
        KeyboardLayout::DutchUsIntl,
        KeyboardLayout::Polish,
        KeyboardLayout::Swedish,
        KeyboardLayout::Japanese,
        KeyboardLayout::Korean,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            KeyboardLayout::MatchLanguage => "Match Windows Language (Recommended)",
            KeyboardLayout::UsQwerty => "United States (QWERTY)",
            KeyboardLayout::GermanQwertz => "Germany (QWERTZ)",
            KeyboardLayout::SwissGerman => "Switzerland — German (QWERTZ)",
            KeyboardLayout::AustrianGerman => "Austria — German (QWERTZ)",
            KeyboardLayout::UkQwerty => "United Kingdom (QWERTY)",
            KeyboardLayout::FrenchAzerty => "France (AZERTY)",
            KeyboardLayout::Spanish => "Spain (QWERTY)",
            KeyboardLayout::Italian => "Italy (QWERTY)",
            KeyboardLayout::PortugueseBr => "Brazil (ABNT2)",
            KeyboardLayout::DutchUsIntl => "Netherlands (US International)",
            KeyboardLayout::Polish => "Poland (Programmers)",
            KeyboardLayout::Swedish => "Sweden (QWERTY)",
            KeyboardLayout::Japanese => "Japan",
            KeyboardLayout::Korean => "Korea",
        }
    }

    /// Input profile for the installed Windows system (includes the CJK IMEs).
    pub const fn input_locale(self, fallback_lang: WindowsLanguage) -> &'static str {
        match self {
            KeyboardLayout::MatchLanguage => fallback_lang.default_input_locale(),
            KeyboardLayout::Japanese => JA_JP_IME_PROFILE,
            KeyboardLayout::Korean => KO_KR_IME_PROFILE,
            _ => self.winpe_input_locale(fallback_lang),
        }
    }

    /// Keyboard-layout-only input locale for Windows Setup (WinPE).
    pub const fn winpe_input_locale(self, fallback_lang: WindowsLanguage) -> &'static str {
        match self {
            KeyboardLayout::MatchLanguage => fallback_lang.winpe_input_locale(),
            KeyboardLayout::UsQwerty => "0409:00000409",
            KeyboardLayout::GermanQwertz => "0407:00000407",
            KeyboardLayout::SwissGerman => "0807:00000807",
            KeyboardLayout::AustrianGerman => "0c07:00000407",
            KeyboardLayout::UkQwerty => "0809:00000809",
            KeyboardLayout::FrenchAzerty => "040c:0000040c",
            KeyboardLayout::Spanish => "0c0a:0000040a",
            KeyboardLayout::Italian => "0410:00000410",
            KeyboardLayout::PortugueseBr => "0416:00010416",
            KeyboardLayout::DutchUsIntl => "0413:00020409",
            KeyboardLayout::Polish => "0415:00000415",
            KeyboardLayout::Swedish => "041d:0000041d",
            KeyboardLayout::Japanese => "0411:00000411",
            KeyboardLayout::Korean => "0412:00000412",
        }
    }

    pub const fn region_locale(self, fallback_lang: WindowsLanguage) -> &'static str {
        match self {
            KeyboardLayout::MatchLanguage => fallback_lang.bcp47(),
            KeyboardLayout::UsQwerty => "en-US",
            KeyboardLayout::GermanQwertz => "de-DE",
            KeyboardLayout::SwissGerman => "de-CH",
            KeyboardLayout::AustrianGerman => "de-AT",
            KeyboardLayout::UkQwerty => "en-GB",
            KeyboardLayout::FrenchAzerty => "fr-FR",
            KeyboardLayout::Spanish => "es-ES",
            KeyboardLayout::Italian => "it-IT",
            KeyboardLayout::PortugueseBr => "pt-BR",
            KeyboardLayout::DutchUsIntl => "nl-NL",
            KeyboardLayout::Polish => "pl-PL",
            KeyboardLayout::Swedish => "sv-SE",
            KeyboardLayout::Japanese => "ja-JP",
            KeyboardLayout::Korean => "ko-KR",
        }
    }
}

/// Windows disallows these characters in local usernames.
const ILLEGAL_USERNAME_CHARS: &[char] = &[
    '\\', '/', '"', '[', ']', ':', '|', '<', '>', '+', '=', ';', ',', '?', '*', '@',
];

/// Windows disallows these characters inside executable file paths (besides drive `:`).
const ILLEGAL_PATH_CHARS: &[char] = &['"', '<', '>', '|', '?', '*'];

/// Reserved Windows device names, built-in account/group names (SAM namespace), and profile folders.
const RESERVED_USERNAMES: &[&str] = &[
    "administrator",
    "administrators",
    "guest",
    "guests",
    "users",
    "everyone",
    "power users",
    "backup operators",
    "remote desktop users",
    "default",
    "default user",
    "defaultaccount",
    "public",
    "all users",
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
    pub windows_language: WindowsLanguage,
    pub keyboard_layout: KeyboardLayout,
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
            windows_language: WindowsLanguage::EnUs,
            keyboard_layout: KeyboardLayout::MatchLanguage,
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

    /// Resolved Windows display language (must match the official Windows 11 ISO language).
    pub fn effective_ui_language(&self) -> &'static str {
        self.windows_language.bcp47()
    }

    /// Resolved regional format & system locale (`UserLocale` / `SystemLocale`).
    pub fn effective_region_locale(&self) -> &'static str {
        self.keyboard_layout.region_locale(self.windows_language)
    }

    /// Resolved Windows `InputLocale` for the installed system (LCID:KLID, or an IME profile for CJK).
    pub fn effective_input_locale(&self) -> &'static str {
        self.keyboard_layout.input_locale(self.windows_language)
    }

    /// Resolved keyboard-layout-only `InputLocale` (LCID:KLID) for Windows Setup (WinPE).
    pub fn effective_winpe_input_locale(&self) -> &'static str {
        self.keyboard_layout
            .winpe_input_locale(self.windows_language)
    }
}

fn contains_control_char(s: &str) -> bool {
    s.chars().any(char::is_control)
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

        let has_valid_prefix = is_valid_windows_exe_prefix(path);
        if !has_valid_prefix {
            errors.push(
                "Custom launcher path must be an absolute Windows path (e.g. C:\\LaunchBox\\BigBox.exe or %LOCALAPPDATA%\\App\\launcher.exe)."
                    .to_string(),
            );
        } else {
            // Reject colons outside the leading drive-letter prefix (e.g. C:\foo:bar\app.exe).
            let rest = if path.as_bytes().get(1) == Some(&b':') {
                &path[2..]
            } else {
                path
            };
            if rest.contains(':') {
                errors.push(
                    "Custom launcher path must not contain ':' outside the drive prefix."
                        .to_string(),
                );
            }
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
        if config.effective_shell_replacement() {
            if config.custom_launcher_path.contains(',') {
                errors.push(
                    "Custom launcher path cannot contain commas (',') when Winlogon Shell Replacement is enabled."
                        .to_string(),
                );
            }
            if config.custom_launcher_args.contains(',') {
                errors.push(
                    "Custom launcher arguments cannot contain commas (',') when Winlogon Shell Replacement is enabled."
                        .to_string(),
                );
            }
        }
    }

    errors
}
