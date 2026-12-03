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
    check_windows_installer_media, detect_windows_install_usbs, encode_autounattend_bytes,
    encode_console_setup_bytes, write_deployment_kit, UTF8_BOM,
};
use lobotomy_os::iso_builder::{write_kit_iso, SECTOR_SIZE};
use lobotomy_os::preset::{deserialize_preset, load_preset, save_preset, serialize_preset};
use lobotomy_os::ps_generator::{
    escape_ps_single_quoted, generate_console_setup_ps1, BLOATWARE_APPX_PATTERNS,
    PROTECTED_APPX_NAMES,
};
use lobotomy_os::usb_flasher::{
    drive_letter_from_root, generate_usb_flash_ps1, validate_flash_request, UsbFlashRequest,
};
use lobotomy_os::xml_generator::{generate_autounattend_xml, UNATTEND_NS};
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
        &PathBuf::from(r"C:\Temp\O'Brien\staging"),
        &PathBuf::from(r"C:\Temp\O'Brien\progress.log"),
    );
    assert!(script.contains("O''Brien''s ISOs"));
    assert!(script.contains("BusType -ne 'USB'"));
    assert!(script.contains("IsSystem -or $disk.IsBoot"));
    assert!(script.contains("dism.exe /Split-Image"));
    assert!(script.contains("Dismount-DiskImage"));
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
