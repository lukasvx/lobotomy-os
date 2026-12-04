//! Windows 11 `autounattend.xml` generator for LobotomyOS.
//!
//! Generates a standards-compliant, well-formed Windows Setup unattended answer
//! file using `quick-xml` so all user-supplied values (such as usernames and
//! passwords containing XML metacharacters) are escaped automatically, then
//! self-parses the output to guarantee well-formedness. The generated
//! `console-setup.ps1` is embedded in a foreign-namespace `<Extensions>` element and
//! extracted to `C:\LobotomyOS` during the specialize pass.

use crate::config::{validate_config, LobotomyConfig};
use crate::ps_generator::{generate_console_setup_ps1, PsGenError};
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use std::io::Cursor;
use thiserror::Error;

pub const UNATTEND_NS: &str = "urn:schemas-microsoft-com:unattend";
pub const WCM_NS: &str = "http://schemas.microsoft.com/WMIConfig/2002/State";
pub const MS_PUBLIC_KEY_TOKEN: &str = "31bf3856ad364e35";

/// PowerShell one-liner executed at first logon to locate `console-setup.ps1`: first the copy
/// extracted to `C:\LobotomyOS` during the specialize pass, then all ready drives
/// (installation USB, secondary VM `kit.iso`, or local).
pub const FIRST_LOGON_COMMAND: &str = concat!(
    "powershell.exe -NoProfile -ExecutionPolicy Bypass -Command \"",
    "$candidates = @('C:\\LobotomyOS\\console-setup.ps1') + @([System.IO.DriveInfo]::GetDrives() ",
    "| Where-Object { $_.IsReady } ",
    "| ForEach-Object { Join-Path $_.RootDirectory.FullName 'console-setup.ps1' }); ",
    "$script = $candidates ",
    "| Where-Object { Test-Path -LiteralPath $_ } ",
    "| Select-Object -First 1; ",
    "if ($script) { ",
    "Start-Process -FilePath 'powershell.exe' ",
    "-ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File',$script ",
    "-Wait -NoNewWindow ",
    "} else { ",
    "New-Item -Path 'C:\\LobotomyOS' -ItemType Directory -Force | Out-Null; ",
    "'ERROR: console-setup.ps1 was not found in C:\\LobotomyOS or on any mounted drive.' ",
    "| Out-File -FilePath 'C:\\LobotomyOS\\setup.log' -Encoding utf8 -Append ",
    "}\""
);

/// Namespace of the LobotomyOS `<Extensions>` payload. Windows Setup ignores elements outside
/// the unattend namespace but keeps them in its cached copy (`C:\Windows\Panther\unattend.xml`).
pub const LOBOTOMY_EXT_NS: &str = "urn:lobotomyos:kit";

/// Specialize-pass loader that runs the `<ExtractScript>` embedded in Windows Setup's cached
/// answer file (kept short: `RunSynchronousCommand/Path` is limited to 259 characters).
pub const SPECIALIZE_EXTRACT_COMMAND: &str = concat!(
    "powershell.exe -NoProfile -ExecutionPolicy Bypass -Command \"",
    "$x = [xml]::new(); $x.Load('C:\\Windows\\Panther\\unattend.xml'); ",
    "& ([scriptblock]::Create($x.unattend.Extensions.ExtractScript)) $x\""
);

/// Runs during the specialize pass to copy the embedded `console-setup.ps1` to `C:\LobotomyOS`,
/// so first-logon setup still works when the installation USB was removed after the first reboot.
pub const EXTRACT_SCRIPT: &str = r#"param([xml]$Xml, [string]$TargetDir = 'C:\LobotomyOS')
$ErrorActionPreference = 'Stop'
New-Item -Path $TargetDir -ItemType Directory -Force | Out-Null
foreach ($file in $Xml.unattend.Extensions.File) {
    $finalPath = Join-Path $TargetDir $file.GetAttribute('name')
    $tempPath = "$finalPath.tmp"
    # XML parsing normalizes line endings to LF; restore CRLF and write UTF-8 with BOM.
    $text = $file.InnerText -replace "`r?`n", "`r`n"
    [System.IO.File]::WriteAllText($tempPath, $text, (New-Object System.Text.UTF8Encoding $true))
    if (Test-Path -LiteralPath $finalPath) {
        Remove-Item -LiteralPath $finalPath -Force
    }
    Move-Item -LiteralPath $tempPath -Destination $finalPath
}
"#;

/// Name of the embedded first-logon script inside `<Extensions>`.
const EMBEDDED_SCRIPT_NAME: &str = "console-setup.ps1";

const LABCONFIG_BYPASS_KEYS: &[(&str, &str)] = &[
    ("BypassTPMCheck", "Bypass Windows 11 TPM 2.0 requirement"),
    (
        "BypassSecureBootCheck",
        "Bypass Windows 11 Secure Boot requirement",
    ),
    (
        "BypassRAMCheck",
        "Bypass Windows 11 minimum RAM requirement",
    ),
    (
        "BypassStorageCheck",
        "Bypass Windows 11 minimum storage requirement",
    ),
    (
        "BypassCPUCheck",
        "Bypass Windows 11 CPU compatibility check",
    ),
];

#[derive(Debug, Error)]
pub enum XmlGenError {
    #[error("Invalid configuration:\n- {}", .0.join("\n- "))]
    InvalidConfig(Vec<String>),

    #[error("XML serialization failed: {0}")]
    Write(#[from] std::io::Error),

    #[error("Generated XML failed self-validation: {0}")]
    SelfCheck(#[from] quick_xml::Error),

    #[error("Generated XML was not valid UTF-8: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
}

type XmlWriter = Writer<Cursor<Vec<u8>>>;

fn write_text_element(w: &mut XmlWriter, tag: &str, text: &str) -> Result<(), std::io::Error> {
    w.write_event(Event::Start(BytesStart::new(tag)))?;
    // Always emit an Event::Text (even when empty) so quick-xml's indenter never
    // inserts newlines/indentation spaces inside empty elements like <Value></Value>.
    w.write_event(Event::Text(BytesText::new(text)))?;
    w.write_event(Event::End(BytesEnd::new(tag)))?;
    Ok(())
}

fn start_component<'a>(name: &'a str) -> BytesStart<'a> {
    let mut comp = BytesStart::new("component");
    comp.push_attribute(("name", name));
    comp.push_attribute(("processorArchitecture", "amd64"));
    comp.push_attribute(("publicKeyToken", MS_PUBLIC_KEY_TOKEN));
    comp.push_attribute(("language", "neutral"));
    comp.push_attribute(("versionScope", "nonSxS"));
    comp
}

fn write_international_settings(
    w: &mut XmlWriter,
    config: &LobotomyConfig,
    winpe: bool,
) -> Result<(), std::io::Error> {
    let comp_name = if winpe {
        "Microsoft-Windows-International-Core-WinPE"
    } else {
        "Microsoft-Windows-International-Core"
    };
    let ui_lang = config.effective_ui_language();
    let region_locale = config.effective_region_locale();
    let input_locale = if winpe {
        config.effective_winpe_input_locale()
    } else {
        config.effective_input_locale()
    };

    w.write_event(Event::Start(start_component(comp_name)))?;

    if winpe {
        w.write_event(Event::Start(BytesStart::new("SetupUILanguage")))?;
        write_text_element(w, "UILanguage", ui_lang)?;
        w.write_event(Event::End(BytesEnd::new("SetupUILanguage")))?;
    }

    write_text_element(w, "InputLocale", input_locale)?;
    write_text_element(w, "SystemLocale", region_locale)?;
    write_text_element(w, "UILanguage", ui_lang)?;
    write_text_element(w, "UILanguageFallback", ui_lang)?;
    write_text_element(w, "UserLocale", region_locale)?;

    w.write_event(Event::End(BytesEnd::new("component")))?;
    Ok(())
}

fn write_windows_pe_pass(w: &mut XmlWriter, config: &LobotomyConfig) -> Result<(), std::io::Error> {
    let mut settings = BytesStart::new("settings");
    settings.push_attribute(("pass", "windowsPE"));
    w.write_event(Event::Start(settings))?;

    // Pre-fill Windows Setup language, region & keyboard so you never enter them twice.
    write_international_settings(w, config, true)?;

    if config.bypass_tpm_checks {
        w.write_event(Event::Start(start_component("Microsoft-Windows-Setup")))?;
        w.write_event(Event::Start(BytesStart::new("RunSynchronous")))?;

        for (idx, (value_name, description)) in LABCONFIG_BYPASS_KEYS.iter().enumerate() {
            let mut cmd = BytesStart::new("RunSynchronousCommand");
            cmd.push_attribute(("wcm:action", "add"));
            w.write_event(Event::Start(cmd))?;

            write_text_element(w, "Order", &(idx + 1).to_string())?;
            write_text_element(w, "Description", description)?;
            let reg_cmd = format!(
                r#"reg.exe add "HKLM\SYSTEM\Setup\LabConfig" /v {value_name} /t REG_DWORD /d 1 /f"#
            );
            write_text_element(w, "Path", &reg_cmd)?;

            w.write_event(Event::End(BytesEnd::new("RunSynchronousCommand")))?;
        }

        w.write_event(Event::End(BytesEnd::new("RunSynchronous")))?;
        w.write_event(Event::End(BytesEnd::new("component")))?;
    }

    w.write_event(Event::End(BytesEnd::new("settings")))?;
    Ok(())
}

fn write_specialize_pass(w: &mut XmlWriter) -> Result<(), std::io::Error> {
    let mut settings = BytesStart::new("settings");
    settings.push_attribute(("pass", "specialize"));
    w.write_event(Event::Start(settings))?;

    w.write_event(Event::Start(start_component(
        "Microsoft-Windows-Deployment",
    )))?;
    w.write_event(Event::Start(BytesStart::new("RunSynchronous")))?;

    let mut cmd = BytesStart::new("RunSynchronousCommand");
    cmd.push_attribute(("wcm:action", "add"));
    w.write_event(Event::Start(cmd))?;

    write_text_element(w, "Order", "1")?;
    write_text_element(
        w,
        "Description",
        "Bypass Microsoft Account requirement (BypassNRO)",
    )?;
    write_text_element(
        w,
        "Path",
        r#"reg.exe add "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\OOBE" /v BypassNRO /t REG_DWORD /d 1 /f"#,
    )?;

    w.write_event(Event::End(BytesEnd::new("RunSynchronousCommand")))?;

    let mut extract_cmd = BytesStart::new("RunSynchronousCommand");
    extract_cmd.push_attribute(("wcm:action", "add"));
    w.write_event(Event::Start(extract_cmd))?;

    write_text_element(w, "Order", "2")?;
    write_text_element(
        w,
        "Description",
        "Copy embedded console-setup.ps1 to C:\\LobotomyOS",
    )?;
    write_text_element(w, "Path", SPECIALIZE_EXTRACT_COMMAND)?;

    w.write_event(Event::End(BytesEnd::new("RunSynchronousCommand")))?;
    w.write_event(Event::End(BytesEnd::new("RunSynchronous")))?;
    w.write_event(Event::End(BytesEnd::new("component")))?;
    w.write_event(Event::End(BytesEnd::new("settings")))?;
    Ok(())
}

fn write_oobe_system_pass(
    w: &mut XmlWriter,
    config: &LobotomyConfig,
) -> Result<(), std::io::Error> {
    let mut settings = BytesStart::new("settings");
    settings.push_attribute(("pass", "oobeSystem"));
    w.write_event(Event::Start(settings))?;

    // Skip Windows 11 OOBE Region, Keyboard & Second Keyboard screens automatically.
    write_international_settings(w, config, false)?;

    w.write_event(Event::Start(start_component(
        "Microsoft-Windows-Shell-Setup",
    )))?;

    // Skip interactive OOBE screens and Microsoft Account prompts.
    w.write_event(Event::Start(BytesStart::new("OOBE")))?;
    write_text_element(w, "HideEULAPage", "true")?;
    write_text_element(w, "HideLocalAccountScreen", "true")?;
    write_text_element(w, "HideOEMRegistrationScreen", "true")?;
    write_text_element(w, "HideOnlineAccountScreens", "true")?;
    // Keep the Wi-Fi page: first-logon setup needs internet for winget, and OOBE skips the
    // page automatically when a wired connection is already up.
    write_text_element(w, "HideWirelessSetupInOOBE", "false")?;
    write_text_element(w, "ProtectYourPC", "3")?;
    w.write_event(Event::End(BytesEnd::new("OOBE")))?;

    // Create local administrator account.
    w.write_event(Event::Start(BytesStart::new("UserAccounts")))?;
    w.write_event(Event::Start(BytesStart::new("LocalAccounts")))?;

    let mut local_account = BytesStart::new("LocalAccount");
    local_account.push_attribute(("wcm:action", "add"));
    w.write_event(Event::Start(local_account))?;

    write_text_element(w, "Name", &config.username)?;
    write_text_element(w, "DisplayName", &config.username)?;
    write_text_element(w, "Group", "Administrators")?;

    w.write_event(Event::Start(BytesStart::new("Password")))?;
    write_text_element(w, "Value", &config.password)?;
    write_text_element(w, "PlainText", "true")?;
    w.write_event(Event::End(BytesEnd::new("Password")))?;

    w.write_event(Event::End(BytesEnd::new("LocalAccount")))?;
    w.write_event(Event::End(BytesEnd::new("LocalAccounts")))?;
    w.write_event(Event::End(BytesEnd::new("UserAccounts")))?;

    // Configure automatic logon if enabled.
    if config.auto_login {
        w.write_event(Event::Start(BytesStart::new("AutoLogon")))?;
        write_text_element(w, "Enabled", "true")?;
        write_text_element(w, "LogonCount", "999999")?;
        write_text_element(w, "Username", &config.username)?;

        w.write_event(Event::Start(BytesStart::new("Password")))?;
        write_text_element(w, "Value", &config.password)?;
        write_text_element(w, "PlainText", "true")?;
        w.write_event(Event::End(BytesEnd::new("Password")))?;

        w.write_event(Event::End(BytesEnd::new("AutoLogon")))?;
    }

    // Execute console-setup.ps1 automatically on first logon.
    w.write_event(Event::Start(BytesStart::new("FirstLogonCommands")))?;

    let mut sync_cmd = BytesStart::new("SynchronousCommand");
    sync_cmd.push_attribute(("wcm:action", "add"));
    w.write_event(Event::Start(sync_cmd))?;

    write_text_element(w, "Order", "1")?;
    write_text_element(w, "Description", "Run LobotomyOS console-setup.ps1")?;
    write_text_element(w, "RequiresUserInput", "false")?;
    write_text_element(w, "CommandLine", FIRST_LOGON_COMMAND)?;

    w.write_event(Event::End(BytesEnd::new("SynchronousCommand")))?;
    w.write_event(Event::End(BytesEnd::new("FirstLogonCommands")))?;

    w.write_event(Event::End(BytesEnd::new("component")))?;
    w.write_event(Event::End(BytesEnd::new("settings")))?;
    Ok(())
}

/// Embed `console-setup.ps1` and its extraction script in a foreign-namespace `<Extensions>` element.
fn write_extensions(w: &mut XmlWriter, console_setup_ps1: &str) -> Result<(), std::io::Error> {
    let mut extensions = BytesStart::new("Extensions");
    extensions.push_attribute(("xmlns", LOBOTOMY_EXT_NS));
    w.write_event(Event::Start(extensions))?;

    write_text_element(w, "ExtractScript", EXTRACT_SCRIPT)?;

    let mut file = BytesStart::new("File");
    file.push_attribute(("name", EMBEDDED_SCRIPT_NAME));
    w.write_event(Event::Start(file))?;
    w.write_event(Event::Text(BytesText::new(console_setup_ps1)))?;
    w.write_event(Event::End(BytesEnd::new("File")))?;

    w.write_event(Event::End(BytesEnd::new("Extensions")))?;
    Ok(())
}

/// Self-check generated XML by parsing every event with `quick-xml` strict tag matching.
fn verify_well_formed_xml(xml: &str) -> Result<(), quick_xml::Error> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = true;
    loop {
        match reader.read_event()? {
            Event::Eof => break,
            Event::Text(e) => {
                // Verify entity unescaping succeeds cleanly.
                let _ = e.unescape()?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Build and self-validate the Windows 11 `autounattend.xml` content.
pub fn generate_autounattend_xml(config: &LobotomyConfig) -> Result<String, XmlGenError> {
    let errors = validate_config(config);
    if !errors.is_empty() {
        return Err(XmlGenError::InvalidConfig(errors));
    }

    let console_setup_ps1 = generate_console_setup_ps1(config).map_err(|err| match err {
        PsGenError::InvalidConfig(errors) => XmlGenError::InvalidConfig(errors),
    })?;

    let mut writer = Writer::new_with_indent(Cursor::new(Vec::new()), b' ', 2);
    writer.write_event(Event::Decl(BytesDecl::new("1.0", Some("utf-8"), None)))?;
    writer.get_mut().get_mut().push(b'\n');

    let mut root = BytesStart::new("unattend");
    root.push_attribute(("xmlns", UNATTEND_NS));
    root.push_attribute(("xmlns:wcm", WCM_NS));
    writer.write_event(Event::Start(root))?;

    write_windows_pe_pass(&mut writer, config)?;
    write_specialize_pass(&mut writer)?;
    write_oobe_system_pass(&mut writer, config)?;
    write_extensions(&mut writer, &console_setup_ps1)?;

    writer.write_event(Event::End(BytesEnd::new("unattend")))?;

    let mut xml_output = String::from_utf8(writer.into_inner().into_inner())?;
    if !xml_output.ends_with('\n') {
        xml_output.push('\n');
    }

    verify_well_formed_xml(&xml_output)?;
    Ok(xml_output)
}
