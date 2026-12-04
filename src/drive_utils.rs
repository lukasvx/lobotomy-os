//! Removable USB drive detection and deployment kit writer for LobotomyOS.

use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const WINDOWS_IMAGE_CANDIDATES: &[&str] = &[
    r"sources\install.wim",
    r"sources\install.esd",
    r"sources\install.swm",
];

/// UTF-8 Byte Order Mark required for Windows PowerShell 5.1 script decoding.
pub const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// Represents a detected removable USB drive.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedDrive {
    pub root: PathBuf,
    pub label: String,
    pub free_gb: f64,
    pub total_gb: f64,
    pub install_image: Option<String>,
    /// Volume serial number (`None` when the volume is unformatted or unreadable).
    pub volume_serial: Option<u32>,
    /// `false` for an unformatted (RAW) stick whose file system Windows does not recognize.
    pub has_filesystem: bool,
}

impl DetectedDrive {
    pub fn is_windows_installer(&self) -> bool {
        self.install_image.is_some()
    }

    /// Whether `other` still describes the same volume (used to detect a swapped USB stick).
    pub fn same_volume_as(&self, other: &DetectedDrive) -> bool {
        self.root == other.root
            && self.has_filesystem == other.has_filesystem
            && self.volume_serial == other.volume_serial
            && self.label == other.label
            && (self.total_gb - other.total_gb).abs() < 0.01
    }

    pub fn display_name(&self) -> String {
        let label_part = if self.label.is_empty() {
            String::new()
        } else {
            format!(" [{}]", self.label)
        };
        match &self.install_image {
            Some(img) => format!("USB {}{label_part} (Verified: {img})", self.root.display()),
            None => format!(
                "USB {}{label_part} (Not a Windows 11 installer)",
                self.root.display()
            ),
        }
    }

    /// Display label used in the Direct USB Flash picker (shows size and volume label).
    pub fn flash_display_name(&self) -> String {
        if !self.has_filesystem {
            return format!(
                "USB {} (unformatted, contents unknown)",
                self.root.display()
            );
        }
        let label_part = if self.label.is_empty() {
            String::new()
        } else {
            format!(" [{}]", self.label)
        };
        format!(
            "USB {}{label_part} ({:.1} GB)",
            self.root.display(),
            self.total_gb
        )
    }
}

/// Metadata describing generated deployment kit files written to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentResult {
    pub target_dir: PathBuf,
    pub autounattend_path: PathBuf,
    pub autounattend_bytes: usize,
    pub console_setup_path: PathBuf,
    pub console_setup_bytes: usize,
}

#[derive(Debug, Error)]
pub enum DriveError {
    #[error("Target path is not a directory: {0}")]
    NotADirectory(PathBuf),

    #[error("I/O error writing deployment kit: {0}")]
    Io(#[from] std::io::Error),
}

/// Trim whitespace and one pair of surrounding double quotes from a pasted path
/// (Explorer's "Copy as path" wraps paths in quotes).
pub fn clean_path_input(input: &str) -> &str {
    let trimmed = input.trim();
    trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .map(str::trim)
        .unwrap_or(trimmed)
}

/// Normalize line endings in a string to Windows CRLF (`\r\n`).
pub fn normalize_crlf(content: &str) -> String {
    content.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// Encode `autounattend.xml` as UTF-8 without BOM and CRLF line endings.
pub fn encode_autounattend_bytes(xml_content: &str) -> Vec<u8> {
    normalize_crlf(xml_content).into_bytes()
}

/// Encode `console-setup.ps1` as UTF-8 with BOM and CRLF line endings for PowerShell 5.1.
pub fn encode_console_setup_bytes(ps_content: &str) -> Vec<u8> {
    let normalized = normalize_crlf(ps_content);
    let mut bytes = Vec::with_capacity(UTF8_BOM.len() + normalized.len());
    bytes.extend_from_slice(UTF8_BOM);
    bytes.extend_from_slice(normalized.as_bytes());
    bytes
}

/// Check whether a drive root contains official Windows 11 installation media.
///
/// Verifies that either `sources\install.wim` or `sources\install.esd` exists
/// on the drive. Returns the matched relative path string, or `None`.
pub fn check_windows_installer_media(drive_root: &Path) -> Option<&'static str> {
    for &rel_path in WINDOWS_IMAGE_CANDIDATES {
        let mut candidate = drive_root.to_path_buf();
        for part in rel_path.split('\\') {
            candidate.push(part);
        }
        if candidate.is_file() {
            return Some(rel_path);
        }
    }
    None
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Query `(volume label, volume serial number)` for a NUL-terminated wide drive root.
#[cfg(windows)]
fn query_volume_info(root_wide: &[u16]) -> Option<(String, u32)> {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;

    let mut vol_name = [0u16; 261];
    let mut fs_name = [0u16; 261];
    let mut serial: u32 = 0;
    let ok = unsafe {
        GetVolumeInformationW(
            root_wide.as_ptr(),
            vol_name.as_mut_ptr(),
            vol_name.len() as u32,
            &mut serial,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            fs_name.as_mut_ptr(),
            fs_name.len() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = vol_name
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(vol_name.len());
    let label = String::from_utf16_lossy(&vol_name[..len])
        .trim()
        .to_string();
    Some((label, serial))
}

/// Return the volume serial number of a drive root such as `E:\` (`None` if unreadable).
#[cfg(windows)]
pub fn volume_serial_number(root: &Path) -> Option<u32> {
    query_volume_info(&to_wide_null(&root.to_string_lossy())).map(|(_, serial)| serial)
}

/// Non-Windows fallback: volume serial numbers are not available.
#[cfg(not(windows))]
pub fn volume_serial_number(_root: &Path) -> Option<u32> {
    None
}

/// Enumerate all currently mounted removable USB drives on Windows.
///
/// Safely degrades to an empty list on non-Windows hosts.
#[cfg(windows)]
pub fn detect_removable_drives() -> Vec<DetectedDrive> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_UNRECOGNIZED_VOLUME};
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::{
        SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX,
    };

    const DRIVE_REMOVABLE: u32 = 2;

    let mut drives = Vec::new();
    let prev_mode = unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX) };

    let bitmask = unsafe { GetLogicalDrives() };
    for idx in 0..26u32 {
        if (bitmask & (1 << idx)) == 0 {
            continue;
        }
        let letter = (b'A' + idx as u8) as char;
        let root_str = format!("{letter}:\\");
        let root_wide = to_wide_null(&root_str);

        let drive_type = unsafe { GetDriveTypeW(root_wide.as_ptr()) };
        if drive_type != DRIVE_REMOVABLE {
            continue;
        }

        let mut free_avail: u64 = 0;
        let mut total_bytes: u64 = 0;
        let mut total_free: u64 = 0;
        let space_ok = unsafe {
            GetDiskFreeSpaceExW(
                root_wide.as_ptr(),
                &mut free_avail,
                &mut total_bytes,
                &mut total_free,
            )
        };
        let has_filesystem = space_ok != 0;
        // Keep unformatted (RAW) sticks so they can still be flashed; skip empty card readers
        // and any other unreadable media as before.
        if !has_filesystem && unsafe { GetLastError() } != ERROR_UNRECOGNIZED_VOLUME {
            continue;
        }

        const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
        let free_gb = ((free_avail as f64 / GIB) * 100.0).round() / 100.0;
        let total_gb = ((total_bytes as f64 / GIB) * 100.0).round() / 100.0;

        let root_path = PathBuf::from(&root_str);
        let (label, volume_serial) = match query_volume_info(&root_wide) {
            Some((label, serial)) => (label, Some(serial)),
            None => (String::new(), None),
        };
        let install_image = if has_filesystem {
            check_windows_installer_media(&root_path).map(str::to_string)
        } else {
            None
        };

        drives.push(DetectedDrive {
            root: root_path,
            label,
            free_gb,
            total_gb,
            install_image,
            volume_serial,
            has_filesystem,
        });
    }

    unsafe {
        SetErrorMode(prev_mode);
    }

    drives
}

/// Non-Windows fallback: safely degrades to an empty drive list.
#[cfg(not(windows))]
pub fn detect_removable_drives() -> Vec<DetectedDrive> {
    Vec::new()
}

/// Split detected removable drives into `(verified_windows_usbs, other_removable_drives)`.
pub fn detect_windows_install_usbs() -> (Vec<DetectedDrive>, Vec<DetectedDrive>) {
    let all = detect_removable_drives();
    all.into_iter().partition(|d| d.is_windows_installer())
}

/// Write `autounattend.xml` and `console-setup.ps1` into the target directory.
///
/// - `autounattend.xml`: UTF-8 without BOM, CRLF line endings.
/// - `console-setup.ps1`: UTF-8 with BOM, CRLF line endings (PowerShell 5.1 compatible).
pub fn write_deployment_kit(
    target_dir: &Path,
    xml_content: &str,
    ps_content: &str,
) -> Result<DeploymentResult, DriveError> {
    if target_dir.exists() && !target_dir.is_dir() {
        return Err(DriveError::NotADirectory(target_dir.to_path_buf()));
    }

    fs::create_dir_all(target_dir)?;

    let xml_path = target_dir.join("autounattend.xml");
    let ps_path = target_dir.join("console-setup.ps1");

    let xml_bytes = encode_autounattend_bytes(xml_content);
    let ps_bytes = encode_console_setup_bytes(ps_content);

    fs::write(&xml_path, &xml_bytes)?;
    fs::write(&ps_path, &ps_bytes)?;

    Ok(DeploymentResult {
        target_dir: target_dir.to_path_buf(),
        autounattend_path: xml_path,
        autounattend_bytes: xml_bytes.len(),
        console_setup_path: ps_path,
        console_setup_bytes: ps_bytes.len(),
    })
}
