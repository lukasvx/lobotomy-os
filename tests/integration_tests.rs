//! Automated verification tests for LobotomyOS.
//!
//! Includes config validation, XML round-trip & escaping, PowerShell 5.1 AST
//! parsing + C# `Add-Type` compilation (on Windows), USB media verification,
//! BOM/CRLF encoding verification, pure-Rust ISO 9660 + Joliet binary parsing,
//! and JSON preset serialization/password-redaction tests.

use lobotomy_os::config::{
    validate_config, validate_custom_launcher, validate_username, ConsoleLauncher, KeyboardLayout,
    LobotomyConfig, WindowsLanguage,
};
use lobotomy_os::drive_utils::{
    check_windows_installer_media, clean_path_input, detect_windows_install_usbs,
    encode_autounattend_bytes, encode_console_setup_bytes, write_deployment_kit, DetectedDrive,
    UTF8_BOM,
};
use lobotomy_os::iso_builder::{
    build_iso_image, write_kit_iso, IsoError, IsoInputFile, SECTOR_SIZE,
};
use lobotomy_os::preset::{
    apply_loaded_preset, deserialize_preset, load_preset, save_preset, serialize_preset,
};
use lobotomy_os::ps_generator::{
    escape_ps_single_quoted, generate_console_setup_ps1, BLOATWARE_APPX_PATTERNS,
    PROTECTED_APPX_NAMES,
};
use lobotomy_os::usb_flasher::{
    build_usb_flash_launcher_cmd, drain_progress_log_content, drive_letter_from_root,
    generate_usb_flash_ps1, resolve_iso_path, validate_flash_request, FlashUpdate, UsbFlashRequest,
};
use lobotomy_os::xml_generator::{
    generate_autounattend_xml, FIRST_LOGON_COMMAND, LOBOTOMY_EXT_NS, SPECIALIZE_EXTRACT_COMMAND,
    UNATTEND_NS,
};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::HashMap;
use std::fs;
use tempfile::tempdir;

#[cfg(windows)]
fn assert_powershell_syntax_valid(script_text: &str) {
    use std::process::Command;

    let dir = tempdir().expect("create temp dir");
    let script_path = dir.path().join("check.ps1");
    let mut bytes = Vec::with_capacity(UTF8_BOM.len() + script_text.len());
    bytes.extend_from_slice(UTF8_BOM);
    bytes.extend_from_slice(script_text.as_bytes());
    fs::write(&script_path, bytes).expect("write temp ps1");

    let escaped_path = script_path.to_string_lossy().replace('\'', "''");
    let ps_check = format!(
        "$tokens = $null; $errors = $null; \
         [void][System.Management.Automation.Language.Parser]::ParseFile('{escaped_path}', [ref]$tokens, [ref]$errors); \
         if ($errors -and $errors.Count -gt 0) {{ \
           $errors | ForEach-Object {{ Write-Error ($_.Extent.StartLineNumber.ToString() + ': ' + $_.Message) }}; \
           exit 1 \
         }}"
    );

    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &ps_check])
        .output()
        .expect("invoke powershell.exe");

    assert!(
        output.status.success(),
        "PowerShell 5.1 syntax error:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(not(windows))]
fn assert_powershell_syntax_valid(_script_text: &str) {
    // Windows PowerShell 5.1 AST verification runs on Windows hosts / Windows CI.
}

/// Extract text values of XML elements along matching tag paths for verification.
fn extract_xml_elements(xml: &str) -> (Vec<String>, HashMap<String, String>) {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = true;

    let mut stack: Vec<String> = Vec::new();
    let mut passes: Vec<String> = Vec::new();
    let mut values: HashMap<String, String> = HashMap::new();

    loop {
        match reader.read_event().expect("parse XML event") {
            Event::Start(e) => {
                let tag = String::from_utf8(e.name().as_ref().to_vec()).unwrap();
                if tag == "settings" {
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"pass" {
                            passes.push(attr.unescape_value().unwrap().into_owned());
                        }
                    }
                }
                stack.push(tag);
                let path = stack.join("/");
                values.entry(path).or_default();
            }
            Event::Text(e) => {
                let path = stack.join("/");
                let text = e.unescape().expect("unescape XML text").into_owned();
                values.entry(path).or_default().push_str(&text);
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }

    (passes, values)
}

#[test]
fn test_valid_usernames() {
    for name in ["Console", "Player1", "O'Brien", "Gamer_2026", "$Console"] {
        assert!(
            validate_username(name).is_empty(),
            "Expected valid username: {name}"
        );
    }
}

#[test]
fn test_invalid_usernames() {
    let long_name = "A".repeat(21);
    let invalid_cases = [
        "",
        "   ",
        " Leading",
        "Trailing ",
        long_name.as_str(),
        "Bad/Name",
        "Bad:Name",
        "Bad@Name",
        "...",
        "User.",
        "Administrator",
        "Administrators",
        "Users",
        "Guests",
        "Everyone",
        "Default",
        "Public",
        "All Users",
        "CON",
        "User\nName",
    ];
    for bad in invalid_cases {
        assert!(
            !validate_username(bad).is_empty(),
            "Expected validation failure for: {bad:?}"
        );
    }
}

#[test]
fn test_control_char_in_password_rejected() {
    let cfg = LobotomyConfig {
        username: "Console".to_string(),
        password: "ok\nnewline".to_string(),
        ..Default::default()
    };
    assert!(!validate_config(&cfg).is_empty());
}

#[test]
fn test_custom_launcher_validation() {
    assert!(validate_custom_launcher(r"C:\LaunchBox\BigBox.exe", "--fullscreen").is_empty());
    assert!(
        validate_custom_launcher(r"%LOCALAPPDATA%\MyLauncher\app.exe", "--mode 'tv'").is_empty()
    );
    assert!(validate_custom_launcher("D:/Games/Shell.EXE", "").is_empty());

    assert!(!validate_custom_launcher("", "").is_empty());
    assert!(!validate_custom_launcher("relative.exe", "").is_empty());
    assert!(!validate_custom_launcher(r"C:\Scripts\start.bat", "").is_empty());
    assert!(!validate_custom_launcher(r#"C:\Bad"Quote\app.exe"#, "").is_empty());
    assert!(!validate_custom_launcher(r"C:\App\app.exe", "bad\narg").is_empty());

    // Custom launcher errors only apply when Custom launcher is selected.
    let playnite_cfg = LobotomyConfig {
        launcher: ConsoleLauncher::Playnite,
        custom_launcher_path: String::new(),
        ..Default::default()
    };
    assert!(validate_config(&playnite_cfg).is_empty());

    let custom_cfg = LobotomyConfig {
        launcher: ConsoleLauncher::Custom,
        custom_launcher_path: String::new(),
        ..Default::default()
    };
    assert!(!validate_config(&custom_cfg).is_empty());
}

#[test]
fn test_default_xml_structure_and_escaping() {
    let cfg = LobotomyConfig {
        username: "O'Brien".to_string(),
        password: r#"P&ss<word>"123'"#.to_string(),
        auto_login: true,
        bypass_tpm_checks: false,
        ..Default::default()
    };

    let xml_text = generate_autounattend_xml(&cfg).expect("generate XML");
    assert!(xml_text.contains(UNATTEND_NS));
    assert!(xml_text.contains("BypassNRO"));

    let (passes, values) = extract_xml_elements(&xml_text);
    assert_eq!(passes, vec!["windowsPE", "specialize", "oobeSystem"]);
    // LabConfig bypasses must NOT be emitted when bypass_tpm_checks is false.
    assert!(!xml_text.contains("BypassTPMCheck"));
    assert!(xml_text.contains("Microsoft-Windows-International-Core-WinPE"));
    assert!(xml_text.contains("Microsoft-Windows-International-Core"));

    let acct_name = values
        .get("unattend/settings/component/UserAccounts/LocalAccounts/LocalAccount/Name")
        .expect("LocalAccount Name");
    let acct_pw = values
        .get("unattend/settings/component/UserAccounts/LocalAccounts/LocalAccount/Password/Value")
        .expect("LocalAccount Password Value");
    let auto_user = values
        .get("unattend/settings/component/AutoLogon/Username")
        .expect("AutoLogon Username");
    let first_logon_cmd = values
        .get("unattend/settings/component/FirstLogonCommands/SynchronousCommand/CommandLine")
        .expect("FirstLogonCommands CommandLine");

    assert_eq!(acct_name, "O'Brien");
    assert_eq!(acct_pw, r#"P&ss<word>"123'"#);
    assert_eq!(auto_user, "O'Brien");
    assert!(first_logon_cmd.contains("console-setup.ps1"));
    assert!(first_logon_cmd.contains("-ExecutionPolicy Bypass"));

    // Extract inner PowerShell -Command payload and validate syntax on Windows.
    let marker = "-Command \"";
    let inner_ps = first_logon_cmd
        .split_once(marker)
        .expect("Command marker")
        .1
        .trim_end_matches('"');
    assert_powershell_syntax_valid(inner_ps);
}

#[test]
fn test_tpm_bypass_and_no_autologin() {
    let cfg = LobotomyConfig {
        username: "Console".to_string(),
        password: String::new(),
        auto_login: false,
        bypass_tpm_checks: true,
        ..Default::default()
    };

    let xml_text = generate_autounattend_xml(&cfg).expect("generate XML");
    let (passes, values) = extract_xml_elements(&xml_text);

    assert_eq!(passes, vec!["windowsPE", "specialize", "oobeSystem"]);
    assert!(xml_text.contains("BypassTPMCheck"));
    assert!(xml_text.contains("BypassSecureBootCheck"));
    assert!(xml_text.contains("BypassRAMCheck"));
    assert!(xml_text.contains("BypassStorageCheck"));
    assert!(xml_text.contains("BypassCPUCheck"));
    assert!(!values.contains_key("unattend/settings/component/AutoLogon/Username"));

    // Regression test: empty password must serialize as exact <Value></Value> with zero
    // embedded newlines or indentation spaces (otherwise Windows sets whitespace as password).
    assert!(xml_text.contains("<Value></Value>"));
    assert!(!xml_text.contains("<Value>\n"));
    assert!(!xml_text.contains("<Value>\r\n"));
    assert_eq!(
        values
            .get("unattend/settings/component/UserAccounts/LocalAccounts/LocalAccount/Password/Value")
            .map(String::as_str),
        Some("")
    );
}

#[test]
fn test_empty_password_with_autologin_has_no_whitespace_in_value() {
    let cfg = LobotomyConfig {
        username: "Console".to_string(),
        password: String::new(),
        auto_login: true,
        ..Default::default()
    };

    let xml_text = generate_autounattend_xml(&cfg).expect("generate XML");
    assert_eq!(xml_text.matches("<Value></Value>").count(), 2);
    assert!(!xml_text.contains("<Value>\n"));
    assert!(!xml_text.contains("<Value>\r\n"));

    let (_, values) = extract_xml_elements(&xml_text);
    assert_eq!(
        values
            .get("unattend/settings/component/UserAccounts/LocalAccounts/LocalAccount/Password/Value")
            .map(String::as_str),
        Some("")
    );
    assert_eq!(
        values
            .get("unattend/settings/component/AutoLogon/Password/Value")
            .map(String::as_str),
        Some("")
    );
}

#[test]
fn test_international_language_and_keyboard_override_in_both_passes() {
    let cfg = LobotomyConfig {
        username: "Console".to_string(),
        windows_language: WindowsLanguage::EnUs,
        keyboard_layout: KeyboardLayout::GermanQwertz,
        ..Default::default()
    };

    let xml_text = generate_autounattend_xml(&cfg).expect("generate XML");
    assert_eq!(
        xml_text.matches("<UILanguage>en-US</UILanguage>").count(),
        3
    );
    assert_eq!(
        xml_text
            .matches("<UILanguageFallback>en-US</UILanguageFallback>")
            .count(),
        2
    );
    assert_eq!(
        xml_text
            .matches("<SystemLocale>de-DE</SystemLocale>")
            .count(),
        2
    );
    assert_eq!(
        xml_text.matches("<UserLocale>de-DE</UserLocale>").count(),
        2
    );
    assert_eq!(
        xml_text
            .matches("<InputLocale>0407:00000407</InputLocale>")
            .count(),
        2
    );
}

#[test]
fn test_escape_ps_single_quoted() {
    assert_eq!(escape_ps_single_quoted("O'Brien's"), "O''Brien''s");
}

#[test]
fn test_protected_packages_not_in_bloat_targets() {
    for protected in PROTECTED_APPX_NAMES {
        for target in BLOATWARE_APPX_PATTERNS {
            assert!(
                !target.to_lowercase().contains(&protected.to_lowercase()),
                "Protected package {protected} overlapped with bloat target {target}"
            );
        }
    }
}

#[test]
fn test_all_config_combinations_parse_cleanly_in_powershell() {
    for &launcher in ConsoleLauncher::ALL {
        for shell_replacement in [true, false] {
            for emergency_fallback in [true, false] {
                let cfg = LobotomyConfig {
                    username: "O'Brien$1`x".to_string(),
                    password: String::new(),
                    auto_login: true,
                    windows_language: WindowsLanguage::EnUs,
                    keyboard_layout: KeyboardLayout::MatchLanguage,
                    launcher,
                    custom_launcher_path: r"C:\O'Brien Games\MyLauncher.exe".to_string(),
                    custom_launcher_args: "--fullscreen --profile 'Living Room' $x".to_string(),
                    shell_replacement,
                    remove_bloatware: true,
                    disable_telemetry: true,
                    disable_gamedvr: true,
                    high_performance_power: true,
                    disable_lock_screen: true,
                    living_room_console_tweaks: true,
                    bypass_tpm_checks: false,
                    emergency_fallback,
                };

                let script = generate_console_setup_ps1(&cfg).expect("generate PS1");
                assert!(script.contains(r"C:\LobotomyOS"));
                assert!(script.contains("setup.log"));
                assert!(script.contains("Microsoft.VCRedist.2015+.x64"));
                assert!(script.contains("Microsoft.VCRedist.2015+.x86"));
                assert!(script.contains("NoLockScreen"));
                assert!(script.contains("AutoGameModeEnabled"));
                assert!(script.contains("HwSchMode"));
                assert!(script.contains("NoAutoRebootWithLoggedOnUsers"));
                assert!(script.contains("48e6b7a6-50f5-4782-a5d4-53bb8f07e226"));

                match launcher {
                    ConsoleLauncher::Playnite => {
                        assert!(script.contains("Playnite.Playnite"));
                        assert!(script.contains("Playnite.FullscreenApp.exe"));
                    }
                    ConsoleLauncher::Steam => {
                        assert!(script.contains("Valve.Steam"));
                        assert!(script.contains("-tenfoot"));
                    }
                    ConsoleLauncher::RetroArch => {
                        assert!(script.contains("Libretro.RetroArch"));
                        assert!(script.contains("retroarch.exe"));
                        assert!(script.contains("--fullscreen"));
                    }
                    ConsoleLauncher::EsDe => {
                        assert!(script.contains("ES-DE.exe"));
                    }
                    ConsoleLauncher::Custom => {
                        assert!(script.contains("O''Brien Games\\MyLauncher.exe"));
                        assert!(script.contains("ExpandEnvironmentVariables"));
                    }
                    ConsoleLauncher::Desktop => {
                        assert!(script.contains("retaining default explorer.exe shell"));
                    }
                }

                if cfg.effective_shell_replacement() {
                    assert!(script.contains("Winlogon"));
                    assert!(script.contains("restore-desktop.ps1"));
                    assert!(script.contains("apply-shell.ps1"));
                }

                if emergency_fallback {
                    assert!(script.contains("LobotomyOS-EmergencyFallback"));
                    assert!(script.contains("VK_E = 0x45"));
                } else {
                    assert!(!script.contains("LobotomyOS-EmergencyFallback"));
                }

                assert_powershell_syntax_valid(&script);
            }
        }
    }
}

#[test]
fn test_all_tweaks_disabled_parses_cleanly() {
    let cfg = LobotomyConfig {
        username: "MinimalUser".to_string(),
        launcher: ConsoleLauncher::Desktop,
        shell_replacement: false,
        remove_bloatware: false,
        disable_telemetry: false,
        disable_gamedvr: false,
        high_performance_power: false,
        disable_lock_screen: false,
        living_room_console_tweaks: false,
        emergency_fallback: false,
        ..Default::default()
    };
    let script = generate_console_setup_ps1(&cfg).expect("generate minimal PS1");
    assert!(!script.contains("NoLockScreen"));
    assert!(!script.contains("HwSchMode"));
    assert_powershell_syntax_valid(&script);
}

#[cfg(windows)]
#[test]
fn test_embedded_emergency_fallback_script_and_csharp_compile() {
    use std::process::Command;

    let cfg = LobotomyConfig {
        username: "Console".to_string(),
        emergency_fallback: true,
        ..Default::default()
    };
    let script = generate_console_setup_ps1(&cfg).expect("generate PS1");
    let start_marker = "$FallbackScriptContent = @'\n";
    let end_marker = "\n'@\n\ntry {";

    let fallback_ps = script
        .split_once(start_marker)
        .expect("start marker")
        .1
        .split_once(end_marker)
        .expect("end marker")
        .0;

    assert_powershell_syntax_valid(fallback_ps);

    let csharp_code = fallback_ps
        .split_once("$csharpCode = @\"\n")
        .expect("csharp start")
        .1
        .split_once("\n\"@")
        .expect("csharp end")
        .0;

    let compile_script = format!(
        "Add-Type -AssemblyName System.Windows.Forms\n\
         $code = @\"\n\
         {csharp_code}\n\
         \"@\n\
         Add-Type -TypeDefinition $code -ReferencedAssemblies System.Windows.Forms\n\
         Write-Output 'CSHARP_COMPILE_OK'\n"
    );

    let dir = tempdir().expect("tempdir");
    let ps_path = dir.path().join("compile_check.ps1");
    let mut bytes = Vec::from(UTF8_BOM);
    bytes.extend_from_slice(compile_script.as_bytes());
    fs::write(&ps_path, bytes).expect("write compile check");

    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &ps_path.to_string_lossy(),
        ])
        .output()
        .expect("run powershell C# compile test");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "C# compile failed:\nSTDOUT:\n{stdout}\nSTDERR:\n{stderr}"
    );
    assert!(stdout.contains("CSHARP_COMPILE_OK"));
}

#[test]
fn test_check_windows_installer_media() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    assert_eq!(check_windows_installer_media(root), None);

    let sources = root.join("sources");
    fs::create_dir(&sources).expect("mkdir sources");
    fs::write(sources.join("install.swm"), b"mock").expect("write swm");
    assert_eq!(
        check_windows_installer_media(root),
        Some(r"sources\install.swm")
    );

    fs::write(sources.join("install.esd"), b"mock").expect("write esd");
    assert_eq!(
        check_windows_installer_media(root),
        Some(r"sources\install.esd")
    );

    fs::write(sources.join("install.wim"), b"mock").expect("write wim");
    assert_eq!(
        check_windows_installer_media(root),
        Some(r"sources\install.wim")
    );
}

#[test]
fn test_usb_flash_request_validation_and_ps1_ast() {
    use std::path::PathBuf;

    assert_eq!(drive_letter_from_root(&PathBuf::from(r"E:\")), Some('E'));
    assert_eq!(drive_letter_from_root(&PathBuf::from(r"f:\")), Some('F'));
    assert_eq!(drive_letter_from_root(&PathBuf::from("/mnt/usb")), None);

    let dir = tempdir().expect("tempdir");
    let fake_iso = dir.path().join("Win11_24H2.iso");
    let not_iso = dir.path().join("notes.txt");
    fs::write(&fake_iso, b"mock-iso").expect("write iso");
    fs::write(&not_iso, b"text").expect("write txt");

    let valid_req = UsbFlashRequest {
        iso_path: fake_iso.clone(),
        target_drive_letter: 'E',
        expected_volume_serial: None,
        xml_content: "<unattend/>".to_string(),
        ps_content: "Write-Host 'hi'".to_string(),
    };
    assert!(validate_flash_request(&valid_req).is_ok());

    // System drive C: must always be rejected.
    let mut c_drive_req = valid_req.clone();
    c_drive_req.target_drive_letter = 'C';
    assert!(validate_flash_request(&c_drive_req).is_err());

    // Non-.iso extension rejected.
    let mut txt_req = valid_req.clone();
    txt_req.iso_path = not_iso;
    assert!(validate_flash_request(&txt_req).is_err());

    // Missing ISO file rejected.
    let mut missing_req = valid_req.clone();
    missing_req.iso_path = dir.path().join("does-not-exist.iso");
    assert!(validate_flash_request(&missing_req).is_err());

    // Generate flash PowerShell 5.1 script with tricky apostrophe path and validate syntax.
    let script = generate_usb_flash_ps1(
        &PathBuf::from(r"C:\O'Brien's ISOs\Win11_English_x64.iso"),
        'E',
        Some(0x1234_ABCD),
        &PathBuf::from(r"C:\Temp\O'Brien\staging"),
        &PathBuf::from(r"C:\Temp\O'Brien\progress.log"),
    );
    assert!(script.contains("O''Brien''s ISOs"));
    // The flash script re-checks the confirmed volume serial before wiping anything.
    assert!(script.contains("$ExpectedVolumeSerial = '305441741'"));
    assert!(script.contains("Win32_LogicalDisk"));
    let serial_check = script.find("$ExpectedVolumeSerial)").expect("serial check");
    assert!(serial_check < script.find("Clear-Disk").expect("Clear-Disk"));
    assert!(script.contains("BusType -ne 'USB'"));
    assert!(script.contains("IsSystem -or $disk.IsBoot"));
    assert!(script.contains("dism.exe /Split-Image"));
    assert!(script.contains("$ErrorActionPreference = 'Continue'"));
    assert!(script.contains("Dismount-DiskImage"));
    assert!(script.contains("foreach ($stagedName in @('autounattend.xml', 'console-setup.ps1'))"));
    assert_powershell_syntax_valid(&script);
}

#[test]
fn test_write_deployment_kit_encodings_and_crlf() {
    let cfg = LobotomyConfig::default();
    let xml_text = generate_autounattend_xml(&cfg).expect("xml");
    let ps_text = generate_console_setup_ps1(&cfg).expect("ps1");

    let dir = tempdir().expect("tempdir");
    let res = write_deployment_kit(dir.path(), &xml_text, &ps_text).expect("write kit");
    assert!(res.autounattend_path.is_file());
    assert!(res.console_setup_path.is_file());

    let xml_raw = fs::read(&res.autounattend_path).expect("read xml");
    let ps_raw = fs::read(&res.console_setup_path).expect("read ps1");

    // autounattend.xml: UTF-8 without BOM, CRLF
    assert!(!xml_raw.starts_with(UTF8_BOM));
    assert!(xml_raw.windows(2).any(|w| w == b"\r\n"));

    // console-setup.ps1: UTF-8 with BOM, CRLF
    assert!(ps_raw.starts_with(UTF8_BOM));
    assert!(ps_raw.windows(2).any(|w| w == b"\r\n"));
}

#[test]
fn test_detect_windows_install_usbs_runs_safely() {
    let (verified, unverified) = detect_windows_install_usbs();
    // Should never panic regardless of attached hardware.
    let _ = (verified.len(), unverified.len());
}

/// Parse root directory records from a sector slice of an ISO 9660 or Joliet image.
fn parse_iso_dir_entries(
    iso: &[u8],
    dir_lba: u32,
    dir_size: u32,
    joliet: bool,
) -> HashMap<String, (u32, u32)> {
    let mut entries = HashMap::new();
    let start = dir_lba as usize * SECTOR_SIZE;
    let end = start + dir_size as usize;
    let mut pos = start;

    while pos < end {
        let rec_len = iso[pos] as usize;
        if rec_len == 0 {
            // Advance to next sector boundary.
            pos = ((pos / SECTOR_SIZE) + 1) * SECTOR_SIZE;
            continue;
        }
        let rec = &iso[pos..pos + rec_len];
        let lba = u32::from_le_bytes(rec[2..6].try_into().unwrap());
        let lba_be = u32::from_be_bytes(rec[6..10].try_into().unwrap());
        assert_eq!(lba, lba_be, "Mismatched both-endian LBA");

        let size = u32::from_le_bytes(rec[10..14].try_into().unwrap());
        let size_be = u32::from_be_bytes(rec[14..18].try_into().unwrap());
        assert_eq!(size, size_be, "Mismatched both-endian data length");

        let flags = rec[25];
        let id_len = rec[32] as usize;
        let id_bytes = &rec[33..33 + id_len];

        if (flags & 0x02) == 0 {
            let name = if joliet {
                let u16s: Vec<u16> = id_bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes(*c))
                    .collect();
                String::from_utf16(&u16s).expect("valid UTF-16BE Joliet name")
            } else {
                String::from_utf8(id_bytes.to_vec()).expect("valid ASCII ISO name")
            };
            entries.insert(name, (lba, size));
        }

        pos += rec_len;
    }

    entries
}

#[test]
fn test_pure_rust_kit_iso_structure_and_exact_payloads() {
    let cfg = LobotomyConfig {
        username: "Console".to_string(),
        launcher: ConsoleLauncher::RetroArch,
        bypass_tpm_checks: true,
        ..Default::default()
    };

    let xml_text = generate_autounattend_xml(&cfg).expect("xml");
    let ps_text = generate_console_setup_ps1(&cfg).expect("ps1");
    let expected_xml = encode_autounattend_bytes(&xml_text);
    let expected_ps = encode_console_setup_bytes(&ps_text);

    let dir = tempdir().expect("tempdir");
    let iso_path = dir.path().join("kit.iso");
    let res = write_kit_iso(&iso_path, &xml_text, &ps_text).expect("build kit.iso");

    let iso = fs::read(&iso_path).expect("read iso");
    assert_eq!(iso.len(), res.total_bytes);
    assert!(iso.len().is_multiple_of(SECTOR_SIZE));
    assert_eq!(iso.len() / SECTOR_SIZE, res.total_sectors as usize);

    // System area (sectors 0..16) must be zeroed.
    assert!(iso[..16 * SECTOR_SIZE].iter().all(|&b| b == 0));

    // Sector 16: Primary Volume Descriptor (PVD)
    let pvd = &iso[16 * SECTOR_SIZE..17 * SECTOR_SIZE];
    assert_eq!(pvd[0], 0x01);
    assert_eq!(&pvd[1..6], b"CD001");
    assert_eq!(pvd[6], 0x01);
    assert!(std::str::from_utf8(&pvd[40..72]).unwrap().trim() == "LOBOTOMYKIT");
    let pvd_total_sectors = u32::from_le_bytes(pvd[80..84].try_into().unwrap());
    assert_eq!(pvd_total_sectors, res.total_sectors);

    // Sector 17: Supplementary Volume Descriptor (Joliet Level 3)
    let svd = &iso[17 * SECTOR_SIZE..18 * SECTOR_SIZE];
    assert_eq!(svd[0], 0x02);
    assert_eq!(&svd[1..6], b"CD001");
    assert_eq!(&svd[88..91], &[0x25, 0x2F, 0x45]); // %/E

    // Sector 18: Volume Descriptor Set Terminator
    let term = &iso[18 * SECTOR_SIZE..19 * SECTOR_SIZE];
    assert_eq!(term[0], 0xFF);
    assert_eq!(&term[1..6], b"CD001");

    // Verify PVD root directory entries
    let pvd_root_lba = u32::from_le_bytes(pvd[158..162].try_into().unwrap());
    let pvd_root_size = u32::from_le_bytes(pvd[166..170].try_into().unwrap());
    let pvd_files = parse_iso_dir_entries(&iso, pvd_root_lba, pvd_root_size, false);
    assert!(pvd_files.contains_key("AUTOUNATTEND.XML;1"));
    assert!(pvd_files.contains_key("CONSOLE_SETUP.PS1;1"));

    // Verify Joliet root directory entries & exact file bytes
    let svd_root_lba = u32::from_le_bytes(svd[158..162].try_into().unwrap());
    let svd_root_size = u32::from_le_bytes(svd[166..170].try_into().unwrap());
    let joliet_files = parse_iso_dir_entries(&iso, svd_root_lba, svd_root_size, true);

    let &(xml_lba, xml_size) = joliet_files
        .get("autounattend.xml;1")
        .expect("Joliet autounattend.xml");
    let &(ps_lba, ps_size) = joliet_files
        .get("console-setup.ps1;1")
        .expect("Joliet console-setup.ps1");

    let xml_slice =
        &iso[xml_lba as usize * SECTOR_SIZE..xml_lba as usize * SECTOR_SIZE + xml_size as usize];
    let ps_slice =
        &iso[ps_lba as usize * SECTOR_SIZE..ps_lba as usize * SECTOR_SIZE + ps_size as usize];

    assert_eq!(xml_slice, expected_xml.as_slice());
    assert_eq!(ps_slice, expected_ps.as_slice());

    // Confirm PVD and Joliet point to the exact same extents.
    assert_eq!(pvd_files["AUTOUNATTEND.XML;1"], (xml_lba, xml_size));
    assert_eq!(pvd_files["CONSOLE_SETUP.PS1;1"], (ps_lba, ps_size));
}

#[test]
fn test_preset_save_load_and_password_redaction() {
    let original = LobotomyConfig {
        username: "LivingRoom".to_string(),
        password: "SuperSecretPassword!".to_string(),
        auto_login: true,
        windows_language: WindowsLanguage::EnUs,
        keyboard_layout: KeyboardLayout::GermanQwertz,
        launcher: ConsoleLauncher::Custom,
        custom_launcher_path: r"C:\LaunchBox\BigBox.exe".to_string(),
        custom_launcher_args: "--fullscreen".to_string(),
        shell_replacement: true,
        remove_bloatware: true,
        disable_telemetry: true,
        disable_gamedvr: false,
        high_performance_power: true,
        disable_lock_screen: true,
        living_room_console_tweaks: false,
        bypass_tpm_checks: true,
        emergency_fallback: true,
    };

    let dir = tempdir().expect("tempdir");
    let preset_path = dir.path().join("living-room.json");

    // Default save excludes password.
    save_preset(&preset_path, &original, false).expect("save preset");
    let raw_json = fs::read_to_string(&preset_path).expect("read json");
    assert!(!raw_json.contains("SuperSecretPassword!"));

    let loaded = load_preset(&preset_path).expect("load preset");
    assert_eq!(loaded.password, "");
    let mut expected_without_pw = original.clone();
    expected_without_pw.password.clear();
    assert_eq!(loaded, expected_without_pw);

    // Explicit opt-in preserves password.
    let json_with_pw = serialize_preset(&original, true).expect("serialize with pw");
    assert!(json_with_pw.contains("SuperSecretPassword!"));
    let roundtrip = deserialize_preset(&json_with_pw).expect("deserialize with pw");
    assert_eq!(roundtrip, original);

    // Unsupported schema version is rejected.
    let bad_schema = raw_json.replace("\"schema_version\": 1", "\"schema_version\": 99");
    assert!(deserialize_preset(&bad_schema).is_err());
}

#[test]
fn test_unicode_smart_quotes_escaped_and_parse_in_powershell() {
    let raw = "O'Brien \u{2018}A\u{2019} \u{201A}B\u{201B}";
    let escaped = escape_ps_single_quoted(raw);
    assert_eq!(
        escaped,
        "O''Brien \u{2018}\u{2018}A\u{2019}\u{2019} \u{201A}\u{201A}B\u{201B}\u{201B}"
    );

    let cfg = LobotomyConfig {
        username: "O\u{2019}Brien".to_string(),
        launcher: ConsoleLauncher::Custom,
        custom_launcher_path: "C:\\O\u{2018}Brien\u{2019}s Games\\App.exe".to_string(),
        custom_launcher_args: "--title \u{201A}TV\u{201B} --fullscreen".to_string(),
        shell_replacement: true,
        ..Default::default()
    };

    let ps1 = generate_console_setup_ps1(&cfg).expect("generate PS1 with smart quotes");
    assert_powershell_syntax_valid(&ps1);

    let flash_ps1 = generate_usb_flash_ps1(
        &std::path::PathBuf::from("C:\\John Doe\\O\u{2019}Brien\\Win11.iso"),
        'E',
        None,
        &std::path::PathBuf::from("C:\\John Doe\\Temp\u{2018}1\u{2019}\\staging"),
        &std::path::PathBuf::from("C:\\John Doe\\Temp\u{2018}1\u{2019}\\progress.log"),
    );
    assert_powershell_syntax_valid(&flash_ps1);

    let launcher_cmd = build_usb_flash_launcher_cmd(&std::path::PathBuf::from(
        "C:\\Users\\John O\u{2019}Brien\\AppData\\Local\\Temp\\lobotomy-flash-1\\flash-usb.ps1",
    ));
    assert_powershell_syntax_valid(&launcher_cmd);
}

#[test]
fn test_custom_launcher_colon_comma_and_slash_handling() {
    assert!(!validate_custom_launcher(r"C:\Bad:Dir\app.exe", "").is_empty());
    assert!(!validate_custom_launcher(r"%LOCALAPPDATA%\Bad:Dir\app.exe", "").is_empty());

    // Commas break Winlogon\Shell multi-shell parsing when shell replacement is enabled.
    let comma_path_cfg = LobotomyConfig {
        launcher: ConsoleLauncher::Custom,
        custom_launcher_path: r"C:\My,Games\app.exe".to_string(),
        shell_replacement: true,
        ..Default::default()
    };
    assert!(!validate_config(&comma_path_cfg).is_empty());

    let comma_args_cfg = LobotomyConfig {
        launcher: ConsoleLauncher::Custom,
        custom_launcher_path: r"C:\Games\app.exe".to_string(),
        custom_launcher_args: "--modes a,b".to_string(),
        shell_replacement: true,
        ..Default::default()
    };
    assert!(!validate_config(&comma_args_cfg).is_empty());

    // In Autostart-only mode, HKCU\Run does not split on commas.
    let autostart_comma_cfg = LobotomyConfig {
        shell_replacement: false,
        ..comma_args_cfg
    };
    assert!(validate_config(&autostart_comma_cfg).is_empty());

    // Forward slashes in custom launcher paths are normalized to backslashes.
    let slash_cfg = LobotomyConfig {
        launcher: ConsoleLauncher::Custom,
        custom_launcher_path: "D:/Games/BigBox/Shell.EXE".to_string(),
        shell_replacement: true,
        ..Default::default()
    };
    let ps1 = generate_console_setup_ps1(&slash_cfg).expect("generate PS1");
    assert!(ps1.contains(r"D:\Games\BigBox\Shell.EXE"));
    assert!(!ps1.contains("D:/Games/BigBox/Shell.EXE"));
    assert_powershell_syntax_valid(&ps1);
}

#[test]
fn test_ps_setup_hardening_invariants() {
    let console_cfg = LobotomyConfig::default();
    let console_ps = generate_console_setup_ps1(&console_cfg).expect("generate default PS1");

    // Debloat caches package queries once and suppresses ms-gamingoverlay popups.
    assert!(console_ps.contains("$AllInstalledPackages = @(Get-AppxPackage -AllUsers"));
    assert!(console_ps.contains("$AllProvisionedPackages = @(Get-AppxProvisionedPackage -Online"));
    assert!(console_ps.contains("UseNexusForGameBarEnabled"));
    assert!(console_ps.contains("ShowStartupPanel"));

    // Set-RegistryValueSafe uses -ErrorAction Stop and -PassThru for reliable error catching.
    assert!(console_ps.contains("New-Item -Path $Path -Force -ErrorAction Stop"));
    assert!(console_ps.contains("New-ItemProperty -Path $Path -Name $Name -Value $Value -PropertyType $Type -Force -ErrorAction Stop"));
    assert!(console_ps.contains("if (Set-RegistryValueSafe -Path 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon' -Name 'Shell' -Value $ShellCommand -Type 'String' -PassThru)"));

    // Power plan, lock screen, and USB selective suspend check $LASTEXITCODE before logging success.
    assert!(console_ps.contains("$dupExit -eq 0"));
    assert!(console_ps.contains("$standbyExit -eq 0 -and $hibExit -eq 0"));
    assert!(console_ps.contains("$acExit -eq 0 -and $dcExit -eq 0 -and $actExit -eq 0"));
    assert!(console_ps.contains("$usbAcExit -eq 0 -and $usbDcExit -eq 0 -and $usbActExit -eq 0"));

    // winget targets the winget source, handles PACKAGE_ALREADY_INSTALLED (-1978335135), and uses -ErrorAction Stop.
    assert!(console_ps.contains("'--source', 'winget'"));
    assert!(console_ps.contains("-1978335135"));
    assert!(console_ps.contains("-Wait -PassThru -NoNewWindow -ErrorAction Stop"));

    // restore-desktop.ps1 and apply-shell.ps1 check Administrator privileges and point users to
    // the .cmd wrappers, which elevate and bypass the default Restricted execution policy.
    assert!(console_ps.contains(
        "Please run C:\\LobotomyOS\\restore-desktop.cmd (it requests Administrator rights)."
    ));
    assert!(console_ps.contains(
        "Please run C:\\LobotomyOS\\apply-shell.cmd (it requests Administrator rights)."
    ));
    assert!(console_ps.contains("Write-ElevatedCmdWrapper -ScriptName 'restore-desktop.ps1'"));
    assert!(console_ps.contains("Write-ElevatedCmdWrapper -ScriptName 'apply-shell.ps1'"));
    assert!(!console_ps.contains("run C:\\LobotomyOS\\apply-shell.ps1"));
    assert!(console_ps.contains("Launcher executable was not found on disk. Keeping explorer.exe"));

    // Emergency fallback uses standard interactive user token (-RunLevel Limited) and -ErrorAction Stop.
    assert!(console_ps.contains("-RunLevel Limited"));
    assert!(!console_ps.contains("-RunLevel Highest"));
    // The first listener instance starts through the task so it never inherits the elevated token.
    assert!(console_ps.contains("Start-ScheduledTask -TaskName $TaskName -ErrorAction Stop"));
    assert!(!console_ps.contains("'-File',$FallbackScriptPath"));
    assert!(console_ps.contains("Register-ScheduledTask -TaskName $TaskName -Action $TaskAction -Trigger $TaskTrigger -Settings $TaskSettings -Principal $TaskPrincipal -Force -ErrorAction Stop"));

    // winget waits (bounded) for internet and retries each package once.
    assert!(console_ps.contains("function Test-InternetReady"));
    assert!(console_ps.contains("$NetworkWaitSeconds = 180"));
    assert!(console_ps.contains("$maxAttempts = 2"));
    let wait_pos = console_ps
        .find("$networkReady = Test-InternetReady")
        .expect("network wait");
    let install_pos = console_ps
        .find("foreach ($pkg in $PackagesToInstall)")
        .expect("install loop");
    assert!(wait_pos < install_pos);

    // Console mode shutdown message vs Standard Desktop shutdown message.
    assert!(console_ps.contains("Rebooting into console mode..."));

    let desktop_cfg = LobotomyConfig {
        launcher: ConsoleLauncher::Desktop,
        shell_replacement: false,
        ..Default::default()
    };
    let desktop_ps = generate_console_setup_ps1(&desktop_cfg).expect("generate desktop PS1");
    assert!(desktop_ps.contains("Rebooting to apply tweaks..."));
    assert!(!desktop_ps.contains("Rebooting into console mode..."));
    assert_powershell_syntax_valid(&desktop_ps);
}

#[test]
fn test_usb_flash_iso_path_resolution_and_space_quoting() {
    let rel = std::path::Path::new("relative-win11.iso");
    let resolved = resolve_iso_path(rel).expect("resolve relative ISO path");
    assert!(resolved.is_absolute());
    assert!(!resolved.to_string_lossy().starts_with(r"\\?\"));

    let cmd = build_usb_flash_launcher_cmd(&std::path::PathBuf::from(
        r"C:\Users\John Doe\AppData\Local\Temp\lobotomy-flash-1\flash-usb.ps1",
    ));
    assert!(cmd.contains("$quotedScript = '\"' + '"));
    assert_powershell_syntax_valid(&cmd);

    // On Windows, verify the Start-Process quoting strategy actually runs a script inside a
    // directory containing spaces and an apostrophe.
    #[cfg(windows)]
    {
        use std::process::Command;

        let base = tempdir().expect("tempdir");
        let tricky_dir = base.path().join("John Doe's Folder");
        fs::create_dir_all(&tricky_dir).expect("mkdir");
        let script_path = tricky_dir.join("echo-ok.ps1");
        fs::write(&script_path, "exit 42\r\n").expect("write ps1");

        let escaped = escape_ps_single_quoted(&script_path.to_string_lossy());
        let test_cmd = format!(
            "$quotedScript = '\"' + '{escaped}' + '\"'; \
             $p = Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',$quotedScript) -Wait -PassThru -NoNewWindow; \
             exit $p.ExitCode"
        );

        let status = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &test_cmd,
            ])
            .status()
            .expect("run powershell Start-Process test");
        assert_eq!(status.code(), Some(42));
    }
}

#[test]
fn test_iso_builder_joliet_limits_and_iso9660_collisions() {
    // 62 ASCII characters (+ ";1" = 64 UCS-2 characters) is the Joliet maximum.
    let ok_name = format!("{}.txt", "a".repeat(58));
    assert_eq!(ok_name.len(), 62);
    let iso = build_iso_image(
        "TESTVOL",
        &[IsoInputFile {
            name: &ok_name,
            data: b"ok",
        }],
    )
    .expect("62-char Joliet filename should succeed");
    assert!(iso.len().is_multiple_of(SECTOR_SIZE));

    // 63 ASCII characters (+ ";1" = 65 UCS-2 characters) must be rejected.
    let too_long = format!("{}.txt", "a".repeat(59));
    assert!(matches!(
        build_iso_image(
            "TESTVOL",
            &[IsoInputFile {
                name: &too_long,
                data: b"no",
            }],
        ),
        Err(IsoError::InvalidFileName(_))
    ));

    // Non-BMP characters (surrogate pairs) must be rejected cleanly without panicking.
    let emoji_name = "🎮".repeat(64);
    assert!(matches!(
        build_iso_image(
            "TESTVOL",
            &[IsoInputFile {
                name: &emoji_name,
                data: b"no",
            }],
        ),
        Err(IsoError::InvalidFileName(_))
    ));

    // Semicolons, dot entries, and Joliet-disallowed characters are rejected.
    for bad_name in [
        ".",
        "..",
        "bad;1.txt",
        "wild*card.txt",
        "what?.txt",
        "colon:name.txt",
    ] {
        assert!(
            matches!(
                build_iso_image(
                    "TESTVOL",
                    &[IsoInputFile {
                        name: bad_name,
                        data: b"no",
                    }],
                ),
                Err(IsoError::InvalidFileName(_))
            ),
            "Expected InvalidFileName for {bad_name:?}"
        );
    }

    // Unicode case-insensitive duplicates in Joliet are rejected.
    assert!(matches!(
        build_iso_image(
            "TESTVOL",
            &[
                IsoInputFile {
                    name: "ä.txt",
                    data: b"1",
                },
                IsoInputFile {
                    name: "Ä.txt",
                    data: b"2",
                },
            ],
        ),
        Err(IsoError::DuplicateFileName(_))
    ));

    // ISO 9660 Level 2 mangling collisions (e.g. '-' vs '_') must be rejected.
    assert!(matches!(
        build_iso_image(
            "TESTVOL",
            &[
                IsoInputFile {
                    name: "a-b.txt",
                    data: b"1",
                },
                IsoInputFile {
                    name: "a_b.txt",
                    data: b"2",
                },
            ],
        ),
        Err(IsoError::DuplicateFileName(_))
    ));
}

#[test]
fn test_first_boot_splash_screen_phases_and_teardown() {
    let cfg = LobotomyConfig::default();
    let script = generate_console_setup_ps1(&cfg).expect("generate PS1");

    assert!(script.contains("class LobotomyProgressBar"));
    assert!(script.contains("class LobotomySplashScreen"));
    assert!(script.contains("Update-SplashProgress -Percent 3"));
    assert!(script
        .contains("Update-SplashProgress -Percent 5 -Phase 'Removing preinstalled bloatware...'"));
    assert!(script.contains(
        "Update-SplashProgress -Percent 56 -Phase 'Installing gaming runtimes and launcher...'"
    ));
    assert!(script.contains(
        "Update-SplashProgress -Percent 86 -Phase 'Configuring Playnite Fullscreen shell...'"
    ));
    assert!(script
        .contains("Update-SplashProgress -Percent 100 -Phase 'Rebooting into console mode...'"));
    assert!(script.contains("Close-SplashScreen"));
    assert_powershell_syntax_valid(&script);
}

#[cfg(windows)]
#[test]
fn test_embedded_splash_screen_csharp_compile_and_behavior() {
    use std::process::Command;

    let cfg = LobotomyConfig::default();
    let script = generate_console_setup_ps1(&cfg).expect("generate PS1");

    let start_marker = "$splashCsharpCode = @'\n";
    let end_marker = "\n'@\n\nif ([Environment]::UserInteractive)";

    let csharp_code = script
        .split_once(start_marker)
        .expect("splash C# start marker")
        .1
        .split_once(end_marker)
        .expect("splash C# end marker")
        .0;

    let compile_script = format!(
        "Add-Type -AssemblyName System.Windows.Forms\n\
         Add-Type -AssemblyName System.Drawing\n\
         $code = @'\n\
         {csharp_code}\n\
         '@\n\
         Add-Type -TypeDefinition $code -ReferencedAssemblies System.Windows.Forms, System.Drawing\n\
         $bar = New-Object LobotomyProgressBar\n\
         $bar.Percent = -10\n\
         if ($bar.Percent -ne 0) {{ throw 'Expected clamp to 0' }}\n\
         $bar.Percent = 150\n\
         if ($bar.Percent -ne 100) {{ throw 'Expected clamp to 100' }}\n\
         $bar.Percent = 42\n\
         if ($bar.Percent -ne 42) {{ throw 'Expected 42' }}\n\
         $bar.Dispose()\n\
         $splash = New-Object LobotomySplashScreen('Console', 'Playnite Fullscreen')\n\
         $splash.UpdateProgress(55, 'Installing Playnite...', 'Downloading via winget...')\n\
         $splash.UpdateDetail('Installed Playnite successfully.')\n\
         $splash.Dispose()\n\
         Write-Output 'SPLASH_COMPILE_AND_BEHAVIOR_OK'\n"
    );

    let dir = tempdir().expect("tempdir");
    let ps_path = dir.path().join("splash_compile_check.ps1");
    let mut bytes = Vec::from(UTF8_BOM);
    bytes.extend_from_slice(compile_script.as_bytes());
    fs::write(&ps_path, bytes).expect("write splash compile check");

    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &ps_path.to_string_lossy(),
        ])
        .output()
        .expect("run powershell splash C# compile test");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "Splash C# compile/behavior test failed:\nSTDOUT:\n{stdout}\nSTDERR:\n{stderr}"
    );
    assert!(stdout.contains("SPLASH_COMPILE_AND_BEHAVIOR_OK"));
}

#[test]
fn test_pt_br_uses_abnt2_input_locale() {
    assert_eq!(
        WindowsLanguage::PtBr.default_input_locale(),
        "0416:00010416"
    );
    assert_eq!(
        KeyboardLayout::PortugueseBr.input_locale(WindowsLanguage::EnUs),
        "0416:00010416"
    );
}

#[test]
fn test_usb_flash_progress_log_draining_preserves_partial_lines() {
    let mut bytes_read = 0usize;

    // First poll sees one complete line and one partial line without a trailing newline.
    let partial = "\u{feff}[PROGRESS:10] Mounting ISO...\r\n[LOG] Verifying disk";
    let (updates1, res1) = drain_progress_log_content(partial, &mut bytes_read, false);
    assert_eq!(updates1.len(), 1);
    assert!(matches!(
        &updates1[0],
        FlashUpdate::Progress { percent: 10, message } if message == "Mounting ISO..."
    ));
    assert!(res1.is_none());

    // Second poll sees the partial line finished plus a final result line.
    let completed =
        "\u{feff}[PROGRESS:10] Mounting ISO...\r\n[LOG] Verifying disk #2\r\n[RESULT:OK] E:\\";
    let (updates2, res2) = drain_progress_log_content(completed, &mut bytes_read, false);
    assert_eq!(updates2.len(), 1);
    assert!(matches!(&updates2[0], FlashUpdate::Log(m) if m == "Verifying disk #2"));
    assert!(res2.is_none());

    // Final flush after process exit consumes the non-newline-terminated RESULT line.
    let (updates3, res3) = drain_progress_log_content(completed, &mut bytes_read, true);
    assert!(updates3.is_empty());
    assert_eq!(res3, Some(Ok(r"E:\".to_string())));
}

#[test]
fn test_cjk_input_locales_use_ime_after_setup_and_keyboard_layout_in_winpe() {
    let cases = [
        (
            WindowsLanguage::JaJp,
            "0411:{03B5835F-F03C-411B-9CE2-AA23E1171E36}{A76C93D9-5523-4E90-AAFA-4DB112F9AC76}",
            "0411:00000411",
        ),
        (
            WindowsLanguage::KoKr,
            "0412:{A028AE76-01B1-46C2-99C4-ACD9858AE02F}{B5FE1F02-D5F2-4445-9C03-C568F23C99A1}",
            "0412:00000412",
        ),
        (
            WindowsLanguage::ZhCn,
            "0804:{81D4E9C9-1D3B-41BC-9E6C-4B40BF79E35E}{FA550B04-5AD7-411F-A5AC-CA038EC515D7}",
            "0804:00000804",
        ),
    ];

    for (lang, ime_profile, keyboard_only) in cases {
        let cfg = LobotomyConfig {
            windows_language: lang,
            keyboard_layout: KeyboardLayout::MatchLanguage,
            ..Default::default()
        };
        assert_eq!(cfg.effective_input_locale(), ime_profile);
        assert_eq!(cfg.effective_winpe_input_locale(), keyboard_only);

        // windowsPE is written before oobeSystem, so the keyboard-only value must come first.
        let xml_text = generate_autounattend_xml(&cfg).expect("generate XML");
        let winpe_pos = xml_text
            .find(&format!("<InputLocale>{keyboard_only}</InputLocale>"))
            .expect("WinPE keyboard-only InputLocale");
        let oobe_pos = xml_text
            .find(&format!("<InputLocale>{ime_profile}</InputLocale>"))
            .expect("oobeSystem IME InputLocale");
        assert!(winpe_pos < oobe_pos);
    }

    // Explicit Japanese/Korean keyboard choices also get the IME after setup.
    assert_eq!(
        KeyboardLayout::Japanese.input_locale(WindowsLanguage::EnUs),
        cases[0].1
    );
    assert_eq!(
        KeyboardLayout::Korean.winpe_input_locale(WindowsLanguage::EnUs),
        "0412:00000412"
    );
    // Non-CJK layouts are identical in both passes.
    assert_eq!(
        KeyboardLayout::GermanQwertz.input_locale(WindowsLanguage::EnUs),
        KeyboardLayout::GermanQwertz.winpe_input_locale(WindowsLanguage::EnUs)
    );
}

#[test]
fn test_clean_path_input_strips_copy_as_path_quotes() {
    assert_eq!(
        clean_path_input(r#""C:\ISOs\Win11.iso""#),
        r"C:\ISOs\Win11.iso"
    );
    assert_eq!(
        clean_path_input(r#"  "D:\My Kits\kit.iso"  "#),
        r"D:\My Kits\kit.iso"
    );
    assert_eq!(clean_path_input(r"  C:\plain\path  "), r"C:\plain\path");
    // Unbalanced quotes are left alone so validation can report them.
    assert_eq!(clean_path_input(r#""C:\half"#), r#""C:\half"#);
    assert_eq!(clean_path_input("\""), "\"");
    assert_eq!(clean_path_input(""), "");
}

#[test]
fn test_apply_loaded_preset_keeps_entered_password() {
    let current = LobotomyConfig {
        password: "typed-secret".to_string(),
        ..Default::default()
    };
    let loaded = LobotomyConfig {
        username: "Living Room".to_string(),
        password: String::new(),
        ..Default::default()
    };
    let (merged, kept) = apply_loaded_preset(&current, loaded);
    assert!(kept);
    assert_eq!(merged.username, "Living Room");
    assert_eq!(merged.password, "typed-secret");

    // A preset that explicitly includes a password wins.
    let with_pw = LobotomyConfig {
        password: "from-preset".to_string(),
        ..Default::default()
    };
    let (merged, kept) = apply_loaded_preset(&current, with_pw);
    assert!(!kept);
    assert_eq!(merged.password, "from-preset");

    // Nothing to keep when no password was entered.
    let (merged, kept) = apply_loaded_preset(&LobotomyConfig::default(), LobotomyConfig::default());
    assert!(!kept);
    assert!(merged.password.is_empty());
}

#[test]
fn test_detected_drive_same_volume_detects_swapped_stick() {
    let original = DetectedDrive {
        root: std::path::PathBuf::from(r"E:\"),
        label: "SANDISK".to_string(),
        free_gb: 28.5,
        total_gb: 28.64,
        install_image: None,
        volume_serial: Some(0xB621_A142),
        has_filesystem: true,
    };
    let mut refreshed = original.clone();
    refreshed.free_gb = 12.0; // Free space changing does not mean a different stick.
    assert!(original.same_volume_as(&refreshed));

    let mut swapped = original.clone();
    swapped.volume_serial = Some(0x0000_1234);
    assert!(!original.same_volume_as(&swapped));

    let mut other_letter = original.clone();
    other_letter.root = std::path::PathBuf::from(r"F:\");
    assert!(!original.same_volume_as(&other_letter));

    let raw = DetectedDrive {
        label: String::new(),
        total_gb: 0.0,
        free_gb: 0.0,
        volume_serial: None,
        has_filesystem: false,
        ..original.clone()
    };
    assert!(!original.same_volume_as(&raw));
    assert!(raw
        .flash_display_name()
        .contains("unformatted, contents unknown"));
    assert!(original.flash_display_name().contains("28.6 GB"));
}

#[cfg(windows)]
#[test]
fn test_volume_serial_matches_wmi_format_used_by_flash_script() {
    use lobotomy_os::drive_utils::volume_serial_number;
    use std::process::Command;

    let serial = volume_serial_number(std::path::Path::new(r"C:\")).expect("C: volume serial");
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-Command",
            "[Convert]::ToUInt32((Get-CimInstance Win32_LogicalDisk -Filter \"DeviceID='C:'\").VolumeSerialNumber, 16)",
        ])
        .output()
        .expect("query WMI volume serial");
    let wmi_serial: u32 = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .expect("parse WMI serial");
    assert_eq!(serial, wmi_serial);
}

#[test]
fn test_xml_embeds_console_setup_for_offline_first_logon() {
    let cfg = LobotomyConfig {
        username: "O'Brien$1`x".to_string(),
        ..Default::default()
    };
    let xml_text = generate_autounattend_xml(&cfg).expect("generate XML");
    let ps_text = generate_console_setup_ps1(&cfg).expect("generate PS1");
    let (passes, values) = extract_xml_elements(&xml_text);
    assert_eq!(passes, vec!["windowsPE", "specialize", "oobeSystem"]);

    // Wi-Fi page stays available so first-logon setup can reach winget.
    assert!(xml_text.contains("<HideWirelessSetupInOOBE>false</HideWirelessSetupInOOBE>"));

    // The embedded script round-trips exactly through XML escaping.
    assert!(xml_text.contains(LOBOTOMY_EXT_NS));
    assert_eq!(
        values.get("unattend/Extensions/File").map(String::as_str),
        Some(ps_text.as_str())
    );
    let extract_script = values
        .get("unattend/Extensions/ExtractScript")
        .expect("ExtractScript");
    assert_powershell_syntax_valid(extract_script);

    // Specialize runs the extractor; documented Path / CommandLine length limits hold.
    let specialize_paths = values
        .get("unattend/settings/component/RunSynchronous/RunSynchronousCommand/Path")
        .expect("RunSynchronous paths");
    assert!(specialize_paths.contains(SPECIALIZE_EXTRACT_COMMAND));
    assert!(SPECIALIZE_EXTRACT_COMMAND.chars().count() <= 259);
    assert!(FIRST_LOGON_COMMAND.chars().count() <= 1024);
    let loader = SPECIALIZE_EXTRACT_COMMAND
        .split_once("-Command \"")
        .expect("loader payload")
        .1
        .trim_end_matches('"');
    assert_powershell_syntax_valid(loader);

    // First logon prefers the extracted local copy, then searches drives.
    let local = FIRST_LOGON_COMMAND
        .find(r"'C:\LobotomyOS\console-setup.ps1'")
        .expect("local copy candidate");
    assert!(
        local
            < FIRST_LOGON_COMMAND
                .find("GetDrives()")
                .expect("drive search")
    );

    // On Windows, run the embedded extractor against the generated answer file and verify
    // it reproduces console-setup.ps1 byte-for-byte (UTF-8 BOM + CRLF) without temp leftovers.
    #[cfg(windows)]
    {
        use std::process::Command;

        let dir = tempdir().expect("tempdir");
        let xml_path = dir.path().join("unattend.xml");
        let target = dir.path().join("Lobotomy O'Target");
        fs::write(&xml_path, encode_autounattend_bytes(&xml_text)).expect("write XML");

        let run = format!(
            "$ErrorActionPreference = 'Stop'; $x = [xml]::new(); $x.Load('{}'); \
             & ([scriptblock]::Create($x.unattend.Extensions.ExtractScript)) $x '{}'",
            escape_ps_single_quoted(&xml_path.to_string_lossy()),
            escape_ps_single_quoted(&target.to_string_lossy())
        );
        for _ in 0..2 {
            // The second run checks that a retried specialize pass overwrites cleanly.
            let output = Command::new("powershell.exe")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &run])
                .output()
                .expect("run extractor");
            assert!(
                output.status.success(),
                "extractor failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        let extracted = fs::read(target.join("console-setup.ps1")).expect("extracted script");
        assert_eq!(extracted, encode_console_setup_bytes(&ps_text));
        let leftovers: Vec<String> = fs::read_dir(&target)
            .expect("list target")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(leftovers, vec!["console-setup.ps1".to_string()]);
    }
}

#[cfg(windows)]
#[test]
fn test_runtime_helper_scripts_and_elevating_cmd_wrappers() {
    use std::process::Command;

    let cfg = LobotomyConfig {
        launcher: ConsoleLauncher::Custom,
        custom_launcher_path: r"C:\Games\O'Neil Front End\app.exe".to_string(),
        custom_launcher_args: "--mode 'tv'".to_string(),
        shell_replacement: true,
        ..Default::default()
    };
    let script = generate_console_setup_ps1(&cfg).expect("generate PS1");
    let block_start = script
        .find("# Each helper .ps1 gets a matching .cmd wrapper")
        .expect("helper block start");
    let block = script[block_start..]
        .split_once(
            "# ---------------------------------------------------------------------------\n# Phase: Install Emergency Fallback",
        )
        .expect("helper block end")
        .0;

    let dir = tempdir().expect("tempdir");
    let block_path = dir.path().join("helper-block.ps1");
    let mut bytes = Vec::from(UTF8_BOM);
    bytes.extend_from_slice(block.as_bytes());
    fs::write(&block_path, bytes).expect("write block");

    // Run the shell block with the launcher "not found" and registry writes stubbed out, so it
    // only produces the helper files inside the temp directory.
    let harness = format!(
        "$ErrorActionPreference = 'Stop'; \
         $LobotomyDir = '{dir}'; \
         function Write-Log {{ param($Message, $Level = 'INFO') }}; \
         function Set-RegistryValueSafe {{ throw 'registry must not be touched in this test' }}; \
         $LauncherCandidates = @('C:\\Games\\O''Neil Front End\\app.exe'); \
         $LauncherArgs = ' --mode ''tv'''; \
         $LauncherFound = $false; \
         $LauncherExe = $LauncherCandidates[0]; \
         . '{block}'",
        dir = escape_ps_single_quoted(&dir.path().to_string_lossy()),
        block = escape_ps_single_quoted(&block_path.to_string_lossy()),
    );
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &harness,
        ])
        .output()
        .expect("run helper block");
    assert!(
        output.status.success(),
        "helper block failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    for name in ["restore-desktop.ps1", "apply-shell.ps1"] {
        let text = fs::read_to_string(dir.path().join(name)).expect("helper script");
        assert_powershell_syntax_valid(text.trim_start_matches('\u{feff}'));
    }
    let apply = fs::read_to_string(dir.path().join("apply-shell.ps1")).expect("apply-shell");
    assert!(apply.contains(r"'C:\Games\O''Neil Front End\app.exe'"));
    assert!(apply.contains("$LauncherArgs = ' --mode ''tv'''"));

    for (cmd_name, ps_name) in [
        ("restore-desktop.cmd", "restore-desktop.ps1"),
        ("apply-shell.cmd", "apply-shell.ps1"),
    ] {
        let bytes = fs::read(dir.path().join(cmd_name)).expect("cmd wrapper");
        assert!(bytes.is_ascii(), "{cmd_name} must be ASCII");
        let text = String::from_utf8(bytes).expect("utf8");
        assert!(text.starts_with("@echo off\r\n"));
        assert!(text.contains("fltmc >nul 2>&1\r\nif not errorlevel 1 goto run\r\n"));
        assert!(text.contains("if /i \"%~1\"==\"--elevated\" goto denied"));
        assert!(text.contains("-ArgumentList '--elevated' -Verb RunAs"));
        assert!(text.contains(&format!(
            ":run\r\npowershell.exe -NoProfile -ExecutionPolicy Bypass -File \"%~dp0{ps_name}\""
        )));
        // goto-based on purpose: a parenthesized block breaks on a stray ')' and loses exit codes.
        assert!(!text.lines().any(|l| l.trim_end().ends_with('(')));
        // Never execute these wrappers here: on an elevated host they would change the real shell.
    }
}
