"""Removable USB drive detection and deployment kit writer for LobotomyOS."""

from __future__ import annotations

import ctypes
from dataclasses import dataclass
from pathlib import Path
import shutil
import sys

DRIVE_REMOVABLE = 2
SEM_FAILCRITICALERRORS = 0x0001
SEM_NOOPENFILEERRORBOX = 0x8000

WINDOWS_IMAGE_CANDIDATES: tuple[str, ...] = (
    r"sources\install.wim",
    r"sources\install.esd",
)


@dataclass(frozen=True)
class DetectedDrive:
    """Represents a detected removable USB drive."""

    root: Path
    label: str
    free_gb: float
    total_gb: float
    install_image: str | None

    @property
    def is_windows_installer(self) -> bool:
        return self.install_image is not None

    @property
    def display_name(self) -> str:
        label_part = f" [{self.label}]" if self.label else ""
        if self.install_image:
            return f"USB {self.root}{label_part} (Verified: {self.install_image})"
        return f"USB {self.root}{label_part} (Not a Windows 11 installer)"


@dataclass(frozen=True)
class DeploymentResult:
    """Metadata describing the generated deployment kit files on disk."""

    target_dir: Path
    autounattend_path: Path
    autounattend_bytes: int
    console_setup_path: Path
    console_setup_bytes: int


def check_windows_installer_media(drive_root: Path) -> str | None:
    """Check whether a drive root contains Windows 11 installation media.

    Verifies that either ``sources\\install.wim`` or ``sources\\install.esd``
    exists on the drive. Returns the matched relative path string, or ``None``.
    """
    for rel_path in WINDOWS_IMAGE_CANDIDATES:
        candidate = drive_root / Path(rel_path.replace("\\", "/"))
        try:
            if candidate.is_file():
                return rel_path
        except OSError:
            continue
    return None


def _get_volume_label(root_str: str) -> str:
    """Query a Windows volume label via kernel32.GetVolumeInformationW."""
    if sys.platform != "win32":
        return ""
    buf = ctypes.create_unicode_buffer(261)
    fs_buf = ctypes.create_unicode_buffer(261)
    try:
        ok = ctypes.windll.kernel32.GetVolumeInformationW(
            ctypes.c_wchar_p(root_str),
            buf,
            ctypes.sizeof(buf),
            None,
            None,
            None,
            fs_buf,
            ctypes.sizeof(fs_buf),
        )
        return buf.value.strip() if ok else ""
    except OSError:
        return ""


def detect_removable_drives() -> list[DetectedDrive]:
    """Enumerate all currently mounted removable USB drives on Windows."""
    if sys.platform != "win32":
        return []

    kernel32 = ctypes.windll.kernel32
    previous_mode = kernel32.SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX)
    drives: list[DetectedDrive] = []

    try:
        bitmask = kernel32.GetLogicalDrives()
        for idx in range(26):
            if not (bitmask & (1 << idx)):
                continue

            letter = chr(ord("A") + idx)
            root_str = f"{letter}:\\"
            drive_type = kernel32.GetDriveTypeW(ctypes.c_wchar_p(root_str))
            if drive_type != DRIVE_REMOVABLE:
                continue

            root_path = Path(root_str)
            try:
                usage = shutil.disk_usage(root_path)
                free_gb = round(usage.free / (1024**3), 2)
                total_gb = round(usage.total / (1024**3), 2)
            except OSError:
                # Skip empty card readers or unreadable removable media.
                continue

            label = _get_volume_label(root_str)
            install_image = check_windows_installer_media(root_path)
            drives.append(
                DetectedDrive(
                    root=root_path,
                    label=label,
                    free_gb=free_gb,
                    total_gb=total_gb,
                    install_image=install_image,
                )
            )
    finally:
        kernel32.SetErrorMode(previous_mode)

    return drives


def detect_windows_install_usbs() -> tuple[list[DetectedDrive], list[DetectedDrive]]:
    """Split detected removable drives into verified Windows 11 USBs and other removable drives."""
    all_removable = detect_removable_drives()
    verified = [d for d in all_removable if d.is_windows_installer]
    unverified = [d for d in all_removable if not d.is_windows_installer]
    return verified, unverified


def write_deployment_kit(
    target_dir: Path,
    xml_content: str,
    ps_content: str,
) -> DeploymentResult:
    """Write autounattend.xml and console-setup.ps1 into the target directory.

    - ``autounattend.xml`` is written as UTF-8 (without BOM) with CRLF line endings.
    - ``console-setup.ps1`` is written as UTF-8 with BOM (``utf-8-sig``) and CRLF
      line endings so Windows PowerShell 5.1 always decodes it accurately.
    """
    target_path = Path(target_dir)
    if target_path.exists() and not target_path.is_dir():
        raise ValueError(f"Target path is not a directory: {target_path}")

    target_path.mkdir(parents=True, exist_ok=True)

    xml_normalized = xml_content.replace("\r\n", "\n").replace("\n", "\r\n")
    ps_normalized = ps_content.replace("\r\n", "\n").replace("\n", "\r\n")

    xml_path = target_path / "autounattend.xml"
    ps_path = target_path / "console-setup.ps1"

    xml_bytes = xml_normalized.encode("utf-8")
    ps_bytes = ps_normalized.encode("utf-8-sig")

    xml_path.write_bytes(xml_bytes)
    ps_path.write_bytes(ps_bytes)

    return DeploymentResult(
        target_dir=target_path,
        autounattend_path=xml_path,
        autounattend_bytes=len(xml_bytes),
        console_setup_path=ps_path,
        console_setup_bytes=len(ps_bytes),
    )
