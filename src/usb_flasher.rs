//! Direct Windows 11 ISO-to-USB flasher for LobotomyOS.
//!
//! Formats a user-selected removable USB drive as bootable UEFI FAT32, copies
//! files from the user's official Microsoft Windows 11 ISO (automatically
//! splitting `sources\install.wim` via built-in `dism.exe /Split-Image` when
//! it exceeds FAT32's 4 GB file limit so Secure Boot stays enabled), and writes
//! `autounattend.xml` and `console-setup.ps1` to the USB root.
//!
//! Legal & safety invariants:
//! - Never downloads, bundles, or modifies the user's official Windows 11 ISO.
//! - Verifies the mounted ISO contains Windows installation media BEFORE touching the USB.
//! - Verifies the target disk is a non-system, non-boot removable USB disk before wiping.

use crate::drive_utils::{
    encode_autounattend_bytes, encode_console_setup_bytes, normalize_crlf, UTF8_BOM,
};
use crate::ps_generator::escape_ps_single_quoted;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use thiserror::Error;

/// Parameters required to flash an official Windows 11 ISO + LobotomyOS kit to a USB drive.
#[derive(Debug, Clone)]
pub struct UsbFlashRequest {
    pub iso_path: PathBuf,
    pub target_drive_letter: char,
    /// Volume serial of the stick the user confirmed; the flash script aborts if the drive
    /// letter now belongs to a different volume (`None` for unformatted sticks).
    pub expected_volume_serial: Option<u32>,
    pub xml_content: String,
    pub ps_content: String,
}

/// Live status updates streamed from the background USB flashing thread to the GUI.
#[derive(Debug, Clone)]
pub enum FlashUpdate {
    Progress { percent: u8, message: String },
    Log(String),
    Finished(Result<String, String>),
}

#[derive(Debug, Error)]
pub enum UsbFlashError {
    #[error("Please select an official Windows 11 .iso file.")]
    MissingIsoPath,

    #[error("Selected ISO file does not exist: {0}")]
    IsoNotFound(PathBuf),

    #[error("Selected file must have a .iso extension: {0}")]
    NotAnIsoFile(PathBuf),

    #[error("ISO path must not contain control characters.")]
    InvalidIsoPathChars,

    #[error(
        "The selected ISO is on a mapped network drive, which the Administrator (UAC) flasher cannot access. Copy the ISO to a local drive first: {0}"
    )]
    NetworkDriveIso(PathBuf),

    #[error("Invalid target USB drive letter '{0}'.")]
    InvalidDriveLetter(char),

    #[error("Refusing to format drive C: (reserved for the Windows system partition).")]
    SystemDriveRejected,

    #[error("Direct USB ISO flashing is only supported on Windows.")]
    UnsupportedPlatform,

    #[error("I/O error preparing USB flash staging files: {0}")]
    Io(#[from] std::io::Error),
}

fn contains_control_char(s: &str) -> bool {
    s.chars().any(char::is_control)
}

/// Resolve an ISO file path into a clean absolute path suitable for `Mount-DiskImage`.
///
/// Relative paths are resolved against the current working directory (so the UAC-elevated
/// PowerShell worker running in `C:\Windows\System32` still finds the ISO), and any Windows
/// `\\?\` verbatim prefix is stripped because `Mount-DiskImage` rejects verbatim paths.
pub fn resolve_iso_path(path: &Path) -> std::io::Result<PathBuf> {
    let abs = std::path::absolute(path)?;
    let raw = abs.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        Ok(PathBuf::from(format!(r"\\{unc}")))
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        Ok(PathBuf::from(stripped))
    } else {
        Ok(abs)
    }
}

/// Build the PowerShell `-Command` payload that launches `flash-usb.ps1` (with UAC elevation
/// when not already running as Administrator), properly quoting paths that contain spaces or
/// single-quote characters.
pub fn build_usb_flash_launcher_cmd(flash_script_path: &Path) -> String {
    let escaped_script = escape_ps_single_quoted(&flash_script_path.to_string_lossy());
    format!(
        "$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator); \
         if ($isAdmin) {{ \
           & powershell.exe -NoProfile -ExecutionPolicy Bypass -File '{escaped_script}'; \
           exit $LASTEXITCODE \
         }} else {{ \
           try {{ \
             $quotedScript = '\"' + '{escaped_script}' + '\"'; \
             $p = Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-WindowStyle','Hidden','-File',$quotedScript) -Verb RunAs -Wait -PassThru; \
             exit $p.ExitCode \
           }} catch {{ \
             Write-Error $_.Exception.Message; \
             exit 1223 \
           }} \
         }}"
    )
}

/// Extract a drive letter (`'A'..='Z'`) from a Windows drive root path such as `E:\`.
pub fn drive_letter_from_root(root: &Path) -> Option<char> {
    let s = root.to_string_lossy();
    let mut chars = s.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let colon = chars.next()?;
    if letter.is_ascii_uppercase() && colon == ':' {
        Some(letter)
    } else {
        None
    }
}

/// Whether `path` is on a mapped network drive letter. Mapped drives belong to the
/// non-elevated logon session, so the UAC-elevated flasher cannot see them.
#[cfg(windows)]
fn is_on_mapped_network_drive(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

    const DRIVE_REMOTE: u32 = 4;

    let Ok(abs) = std::path::absolute(path) else {
        return false;
    };
    let Some(letter) = drive_letter_from_root(&abs) else {
        return false;
    };
    let root: Vec<u16> = format!("{letter}:\\")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
}

#[cfg(not(windows))]
fn is_on_mapped_network_drive(_path: &Path) -> bool {
    false
}

/// Validate a USB flash request before launching the elevated worker.
pub fn validate_flash_request(req: &UsbFlashRequest) -> Result<(), UsbFlashError> {
    let iso_str = req.iso_path.to_string_lossy();
    if iso_str.trim().is_empty() {
        return Err(UsbFlashError::MissingIsoPath);
    }
    if contains_control_char(&iso_str) {
        return Err(UsbFlashError::InvalidIsoPathChars);
    }
    if !req.iso_path.is_file() {
        return Err(UsbFlashError::IsoNotFound(req.iso_path.clone()));
    }
    let ext_ok = req
        .iso_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("iso"));
    if !ext_ok {
        return Err(UsbFlashError::NotAnIsoFile(req.iso_path.clone()));
    }
    if is_on_mapped_network_drive(&req.iso_path) {
        return Err(UsbFlashError::NetworkDriveIso(req.iso_path.clone()));
    }

    let letter = req.target_drive_letter.to_ascii_uppercase();
    if !letter.is_ascii_uppercase() {
        return Err(UsbFlashError::InvalidDriveLetter(req.target_drive_letter));
    }
    if letter == 'C' {
        return Err(UsbFlashError::SystemDriveRejected);
    }

    Ok(())
}

/// Generate the Windows PowerShell 5.1 script that performs the safe USB flash.
///
/// The script:
/// 1. Mounts and validates the user's official Windows 11 ISO before touching the USB.
/// 2. Verifies the target drive is a non-system, non-boot removable USB disk (>= 7.5 GB) and,
///    when `expected_volume_serial` is known, that it is still the volume the user confirmed.
/// 3. Wipes, initializes (MBR active), and formats a FAT32 partition (<= 32 GB for FAT32 compatibility).
/// 4. Copies all Windows 11 setup files, automatically using `dism.exe /Split-Image` if `install.wim` > 4 GB.
/// 5. Writes `autounattend.xml` and `console-setup.ps1` to the USB root.
/// 6. Always dismounts the ISO in `finally`.
pub fn generate_usb_flash_ps1(
    iso_path: &Path,
    target_drive_letter: char,
    expected_volume_serial: Option<u32>,
    staging_dir: &Path,
    progress_log_path: &Path,
) -> String {
    let safe_iso = escape_ps_single_quoted(&iso_path.to_string_lossy());
    let safe_letter = target_drive_letter.to_ascii_uppercase();
    let expected_serial = expected_volume_serial
        .map(|serial| serial.to_string())
        .unwrap_or_default();
    let safe_staging = escape_ps_single_quoted(&staging_dir.to_string_lossy());
    let safe_log = escape_ps_single_quoted(&progress_log_path.to_string_lossy());

    format!(
        r#"#Requires -Version 5.1
<#
.SYNOPSIS
    LobotomyOS Native Windows 11 ISO-to-USB Flasher
.DESCRIPTION
    Mounts an official Windows 11 ISO, formats the verified removable USB drive
    as bootable UEFI FAT32 (auto-splitting install.wim if > 4 GB via DISM),
    copies Windows Setup files, and writes autounattend.xml + console-setup.ps1.
#>

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$IsoPath = '{safe_iso}'
$TargetLetter = '{safe_letter}'
$ExpectedVolumeSerial = '{expected_serial}'
$StagingDir = '{safe_staging}'
$ProgressLog = '{safe_log}'

function Write-FlashStatus {{
    param(
        [int]$Percent,
        [string]$Message
    )
    $line = "[PROGRESS:$Percent] $Message"
    try {{
        Add-Content -LiteralPath $ProgressLog -Value $line -Encoding UTF8
    }} catch {{
        # Ignore transient log contention
    }}
}}

function Write-FlashLog {{
    param([string]$Message)
    $line = "[LOG] $Message"
    try {{
        Add-Content -LiteralPath $ProgressLog -Value $line -Encoding UTF8
    }} catch {{
        # Ignore transient log contention
    }}
}}

$isoMounted = $false

try {{
    Write-FlashStatus 5 'Checking Administrator privileges...'
    $isAdmin = ([Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator
    )
    if (-not $isAdmin) {{
        throw 'Administrator privileges are required to format and flash a USB drive.'
    }}

    if ($TargetLetter -eq 'C') {{
        throw 'Refusing to format drive C:.'
    }}

    if (-not (Test-Path -LiteralPath $IsoPath)) {{
        throw "Windows 11 ISO not found at: $IsoPath"
    }}

    Write-FlashStatus 10 'Mounting and verifying official Windows 11 ISO...'
    $mountResult = Mount-DiskImage -ImagePath $IsoPath -StorageType ISO -PassThru
    $isoMounted = $true

    $isoLetter = $null
    for ($attempt = 0; $attempt -lt 15; $attempt++) {{
        $vol = Get-Volume -DiskImage $mountResult -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($vol -and $vol.DriveLetter) {{
            $isoLetter = $vol.DriveLetter
            break
        }}
        Start-Sleep -Milliseconds 500
    }}

    if (-not $isoLetter) {{
        throw 'Could not determine drive letter for the mounted Windows 11 ISO.'
    }}

    $isoRoot = "$isoLetter`:\"
    Write-FlashLog "Mounted ISO at $isoRoot"

    $wimPath = Join-Path $isoRoot 'sources\install.wim'
    $esdPath = Join-Path $isoRoot 'sources\install.esd'
    $swmPath = Join-Path $isoRoot 'sources\install.swm'
    $efiBoot = Join-Path $isoRoot 'efi\boot\bootx64.efi'
    $bootMgrEfi = Join-Path $isoRoot 'bootmgr.efi'

    $hasInstallImage = (Test-Path -LiteralPath $wimPath) -or (Test-Path -LiteralPath $esdPath) -or (Test-Path -LiteralPath $swmPath)
    if (-not $hasInstallImage) {{
        throw 'The selected ISO does not contain sources\install.wim, install.esd, or install.swm. Please select an official Windows 11 ISO.'
    }}
    if (-not ((Test-Path -LiteralPath $efiBoot) -or (Test-Path -LiteralPath $bootMgrEfi))) {{
        throw 'The selected ISO is missing UEFI boot files (efi\boot\bootx64.efi). Please select an official 64-bit Windows 11 ISO.'
    }}

    Write-FlashStatus 18 "Verifying target USB drive $TargetLetter`:..."
    $driveInfo = New-Object System.IO.DriveInfo("$TargetLetter`:\")
    if ($driveInfo.DriveType -ne [System.IO.DriveType]::Removable) {{
        throw "Drive $TargetLetter`: is not a removable USB drive (DriveType=$($driveInfo.DriveType)). Aborting for safety."
    }}

    # Make sure the drive letter still belongs to the USB stick confirmed in the GUI.
    if ($ExpectedVolumeSerial) {{
        $logicalDisk = Get-CimInstance -ClassName Win32_LogicalDisk -Filter "DeviceID='$TargetLetter`:'" -ErrorAction Stop
        $actualSerial = $null
        if ($logicalDisk -and $logicalDisk.VolumeSerialNumber) {{
            $actualSerial = [Convert]::ToUInt32($logicalDisk.VolumeSerialNumber, 16)
        }}
        if ($actualSerial -ne [uint32]$ExpectedVolumeSerial) {{
            throw "Drive $TargetLetter`: is no longer the USB stick selected in LobotomyOS (volume serial changed). Aborting for safety; click Refresh and try again."
        }}
    }}

    $partition = Get-Partition -DriveLetter $TargetLetter -ErrorAction Stop
    $disk = Get-Disk -Number $partition.DiskNumber -ErrorAction Stop

    if ($disk.IsSystem -or $disk.IsBoot) {{
        throw "Disk $($disk.Number) is marked as a System or Boot disk. Aborting for safety."
    }}
    if ($disk.BusType -ne 'USB') {{
        throw "Disk $($disk.Number) has BusType '$($disk.BusType)' instead of 'USB'. Aborting for safety."
    }}
    if ($disk.Size -lt 7500000000) {{
        throw "USB drive is too small ($([math]::Round($disk.Size / 1GB, 2)) GB). An 8 GB or larger USB drive is required for Windows 11."
    }}

    $diskNumber = $disk.Number
    $diskSizeBytes = $disk.Size
    Write-FlashLog "Verified USB Disk #$diskNumber ($($disk.FriendlyName), $([math]::Round($diskSizeBytes / 1GB, 2)) GB)."

    Write-FlashStatus 28 "Erasing and formatting USB Disk #$diskNumber as bootable UEFI FAT32..."
    Clear-Disk -Number $diskNumber -RemoveData -RemoveOEM -Confirm:$false
    Initialize-Disk -Number $diskNumber -PartitionStyle MBR

    # Windows FAT32 format supports partitions up to 32 GiB; cap at 32000 MB on larger USB sticks.
    if ($diskSizeBytes -gt 34359738368) {{
        Write-FlashLog 'USB drive is larger than 32 GB; creating a 32 GB bootable FAT32 installer partition.'
        $newPart = New-Partition -DiskNumber $diskNumber -Size 32000MB -IsActive -AssignDriveLetter
    }} else {{
        $newPart = New-Partition -DiskNumber $diskNumber -UseMaximumSize -IsActive -AssignDriveLetter
    }}

    Format-Volume -Partition $newPart -FileSystem FAT32 -NewFileSystemLabel 'LOBOTOMYOS' -Confirm:$false | Out-Null

    $usbLetter = $newPart.DriveLetter
    if (-not $usbLetter -or $usbLetter -eq [char]0) {{
        $refreshed = Get-Partition -DiskNumber $diskNumber | Where-Object {{ $_.DriveLetter -and $_.DriveLetter -ne [char]0 }} | Select-Object -First 1
        if ($refreshed) {{
            $usbLetter = $refreshed.DriveLetter
        }}
    }}
    if (-not $usbLetter -or $usbLetter -eq [char]0) {{
        throw 'Formatted USB partition did not receive a drive letter.'
    }}
    $usbRoot = "$usbLetter`:\"
    Write-FlashLog "Formatted USB as FAT32 at $usbRoot"

    $needsWimSplit = $false
    if (Test-Path -LiteralPath $wimPath) {{
        $wimSize = (Get-Item -LiteralPath $wimPath).Length
        if ($wimSize -gt 4000000000) {{
            $needsWimSplit = $true
            Write-FlashLog ("install.wim is $([math]::Round($wimSize / 1GB, 2)) GB (> 4 GB FAT32 limit); will split cleanly with DISM for Secure Boot compatibility.")
        }}
    }}

    $isoSrcTrim = $isoRoot.TrimEnd('\')
    $usbDstTrim = $usbRoot.TrimEnd('\')

    if ($needsWimSplit) {{
        Write-FlashStatus 45 'Copying Windows 11 setup files to USB (this may take a few minutes)...'
        & robocopy.exe "$isoSrcTrim\" "$usbDstTrim\" /E /XF "install.wim" /R:2 /W:2 /NFL /NDL /NJH /NJS /NP | Out-Null
        if ($LASTEXITCODE -ge 8) {{
            throw "robocopy failed with exit code $LASTEXITCODE while copying Windows 11 setup files."
        }}

        Write-FlashStatus 72 'Splitting install.wim into FAT32-compatible .swm chunks via DISM...'
        $swmTarget = Join-Path $usbRoot 'sources\install.swm'
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try {{
            $dismOut = & dism.exe /Split-Image "/ImageFile:$wimPath" "/SWMFile:$swmTarget" /FileSize:3800 2>&1 | Out-String
            $dismExit = $LASTEXITCODE
        }} finally {{
            $ErrorActionPreference = $prevEap
        }}
        if ($dismExit -ne 0) {{
            throw "DISM /Split-Image failed (ExitCode=$dismExit): $dismOut"
        }}
        Write-FlashLog 'Successfully split install.wim into FAT32-compatible install.swm files.'
    }} else {{
        Write-FlashStatus 50 'Copying all Windows 11 setup files to USB (this may take several minutes)...'
        & robocopy.exe "$isoSrcTrim\" "$usbDstTrim\" /E /R:2 /W:2 /NFL /NDL /NJH /NJS /NP | Out-Null
        if ($LASTEXITCODE -ge 8) {{
            throw "robocopy failed with exit code $LASTEXITCODE while copying Windows 11 setup files."
        }}
    }}

    Write-FlashStatus 92 'Installing LobotomyOS autounattend.xml and console-setup.ps1...'
    Copy-Item -LiteralPath (Join-Path $StagingDir 'autounattend.xml') -Destination (Join-Path $usbRoot 'autounattend.xml') -Force
    Copy-Item -LiteralPath (Join-Path $StagingDir 'console-setup.ps1') -Destination (Join-Path $usbRoot 'console-setup.ps1') -Force

    if (-not ((Test-Path -LiteralPath (Join-Path $usbRoot 'autounattend.xml')) -and (Test-Path -LiteralPath (Join-Path $usbRoot 'console-setup.ps1')))) {{
        throw 'Failed to verify autounattend.xml and console-setup.ps1 on the USB root.'
    }}

    Write-FlashStatus 100 "Bootable LobotomyOS Windows 11 USB ready at $usbRoot"
    Add-Content -LiteralPath $ProgressLog -Value "[RESULT:OK] $usbRoot" -Encoding UTF8
}} catch {{
    $errMsg = $_.Exception.Message -replace "`r|`n", ' '
    try {{
        Add-Content -LiteralPath $ProgressLog -Value "[RESULT:ERROR] $errMsg" -Encoding UTF8
    }} catch {{
    }}
    exit 1
}} finally {{
    if ($isoMounted) {{
        try {{
            Dismount-DiskImage -ImagePath $IsoPath -ErrorAction SilentlyContinue | Out-Null
        }} catch {{
        }}
    }}
    foreach ($stagedName in @('autounattend.xml', 'console-setup.ps1')) {{
        try {{
            $stagedFile = Join-Path $StagingDir $stagedName
            if (Test-Path -LiteralPath $stagedFile) {{
                Remove-Item -LiteralPath $stagedFile -Force -ErrorAction SilentlyContinue
            }}
        }} catch {{
        }}
    }}
}}
"#
    )
}

/// Parse newly completed lines from a USB flash `progress.log` starting at `*bytes_read`.
///
/// Unless `flush_partial` is `true`, only newline-terminated lines are consumed so a line
/// read mid-write is never prematurely skipped on the next poll.
pub fn drain_progress_log_content(
    content: &str,
    bytes_read: &mut usize,
    flush_partial: bool,
) -> (Vec<FlashUpdate>, Option<Result<String, String>>) {
    let mut updates = Vec::new();
    let mut final_result = None;

    if *bytes_read >= content.len() || !content.is_char_boundary(*bytes_read) {
        return (updates, final_result);
    }

    let unread = &content[*bytes_read..];
    let chunk = if flush_partial {
        *bytes_read = content.len();
        unread
    } else if let Some(last_nl) = unread.rfind('\n') {
        let end = last_nl + 1;
        *bytes_read += end;
        &unread[..end]
    } else {
        return (updates, final_result);
    };

    for line in chunk.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if let Some(rest) = trimmed.strip_prefix("[PROGRESS:") {
            if let Some((pct_str, msg)) = rest.split_once("] ") {
                if let Ok(percent) = pct_str.parse::<u8>() {
                    updates.push(FlashUpdate::Progress {
                        percent,
                        message: msg.to_string(),
                    });
                }
            }
        } else if let Some(msg) = trimmed.strip_prefix("[LOG] ") {
            updates.push(FlashUpdate::Log(msg.to_string()));
        } else if let Some(ok_root) = trimmed.strip_prefix("[RESULT:OK] ") {
            final_result = Some(Ok(ok_root.to_string()));
        } else if let Some(err_msg) = trimmed.strip_prefix("[RESULT:ERROR] ") {
            final_result = Some(Err(err_msg.to_string()));
        }
    }

    (updates, final_result)
}

/// Start flashing an official Windows 11 ISO + LobotomyOS kit onto a USB drive in a background thread.
///
/// Returns an `mpsc::Receiver<FlashUpdate>` that streams live progress updates and completion status.
#[cfg(windows)]
pub fn start_usb_flash_job(
    req: UsbFlashRequest,
    on_update_wake: Option<Box<dyn Fn() + Send + 'static>>,
) -> Result<mpsc::Receiver<FlashUpdate>, UsbFlashError> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    validate_flash_request(&req)?;
    let resolved_iso_path = resolve_iso_path(&req.iso_path)?;

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let staging_dir = std::env::temp_dir().join(format!("lobotomy-flash-{ts}"));
    fs::create_dir_all(&staging_dir)?;

    let xml_path = staging_dir.join("autounattend.xml");
    let ps_path = staging_dir.join("console-setup.ps1");
    let progress_log_path = staging_dir.join("progress.log");
    let flash_script_path = staging_dir.join("flash-usb.ps1");

    let stage_result: std::io::Result<()> = (|| {
        fs::write(&xml_path, encode_autounattend_bytes(&req.xml_content))?;
        fs::write(&ps_path, encode_console_setup_bytes(&req.ps_content))?;
        fs::write(&progress_log_path, b"")?;

        let flash_script = generate_usb_flash_ps1(
            &resolved_iso_path,
            req.target_drive_letter,
            req.expected_volume_serial,
            &staging_dir,
            &progress_log_path,
        );
        let normalized = normalize_crlf(&flash_script);
        let mut script_bytes = Vec::with_capacity(UTF8_BOM.len() + normalized.len());
        script_bytes.extend_from_slice(UTF8_BOM);
        script_bytes.extend_from_slice(normalized.as_bytes());
        fs::write(&flash_script_path, script_bytes)?;
        Ok(())
    })();

    if let Err(err) = stage_result {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(UsbFlashError::Io(err));
    }

    let (tx, rx) = mpsc::channel();

    std::thread::spawn(move || {
        let notify = || {
            if let Some(ref wake) = on_update_wake {
                wake();
            }
        };

        let _ = tx.send(FlashUpdate::Progress {
            percent: 2,
            message: "Requesting Administrator permission (UAC) to flash USB...".to_string(),
        });
        notify();

        let launcher_cmd = build_usb_flash_launcher_cmd(&flash_script_path);

        let mut child = match Command::new("powershell.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &launcher_cmd,
            ])
            .spawn()
        {
            Ok(c) => c,
            Err(err) => {
                let _ = fs::remove_dir_all(&staging_dir);
                let _ = tx.send(FlashUpdate::Finished(Err(format!(
                    "Failed to launch PowerShell USB flasher: {err}"
                ))));
                notify();
                return;
            }
        };

        let mut bytes_read = 0usize;
        let mut final_result: Option<Result<String, String>> = None;

        let drain_log = |bytes_read: &mut usize,
                         final_result: &mut Option<Result<String, String>>,
                         flush_partial: bool| {
            if let Ok(content) = fs::read_to_string(&progress_log_path) {
                let (updates, result) =
                    drain_progress_log_content(&content, bytes_read, flush_partial);
                for update in updates {
                    let _ = tx.send(update);
                    notify();
                }
                if result.is_some() {
                    *final_result = result;
                }
            }
        };

        let exit_status = loop {
            drain_log(&mut bytes_read, &mut final_result, false);
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => std::thread::sleep(Duration::from_millis(250)),
                Err(err) => break Err(err),
            }
        };

        // Drain any final lines written right before exit.
        drain_log(&mut bytes_read, &mut final_result, true);
        let _ = fs::remove_dir_all(&staging_dir);

        let outcome = match final_result {
            Some(res) => res,
            None => match exit_status {
                Ok(status) if status.code() == Some(1223) => Err(
                    "Administrator permission (UAC) was cancelled. USB drive was not modified."
                        .to_string(),
                ),
                Ok(status) if status.success() => Err(
                    "USB flasher exited without confirming completion. Please check the USB drive and try again."
                        .to_string(),
                ),
                Ok(status) => Err(format!(
                    "USB flasher exited unexpectedly (code {:?}).",
                    status.code()
                )),
                Err(err) => Err(format!("Failed waiting for USB flasher: {err}")),
            },
        };

        let _ = tx.send(FlashUpdate::Finished(outcome));
        notify();
    });

    Ok(rx)
}

#[cfg(not(windows))]
pub fn start_usb_flash_job(
    _req: UsbFlashRequest,
    _on_update_wake: Option<Box<dyn Fn() + Send + 'static>>,
) -> Result<mpsc::Receiver<FlashUpdate>, UsbFlashError> {
    Err(UsbFlashError::UnsupportedPlatform)
}
