"""Windows 11 autounattend.xml generator for LobotomyOS.

Generates a standards-compliant, well-formed Windows Setup unattended answer
file using ElementTree so all user-supplied values (such as usernames and
passwords containing XML metacharacters) are properly escaped.
"""

from __future__ import annotations

import xml.etree.ElementTree as ET
from xml.dom import minidom

from config import LobotomyConfig, validate_config

UNATTEND_NS = "urn:schemas-microsoft-com:unattend"
WCM_NS = "http://schemas.microsoft.com/WMIConfig/2002/State"
MS_PUBLIC_KEY_TOKEN = "31bf3856ad364e35"

ET.register_namespace("", UNATTEND_NS)
ET.register_namespace("wcm", WCM_NS)

# PowerShell one-liner executed at first logon to locate console-setup.ps1
# across all ready drives (installation USB, secondary VM kit.iso, or local).
FIRST_LOGON_COMMAND = (
    "powershell.exe -NoProfile -ExecutionPolicy Bypass -Command \""
    "$script = [System.IO.DriveInfo]::GetDrives() "
    "| Where-Object { $_.IsReady } "
    "| ForEach-Object { Join-Path $_.RootDirectory.FullName 'console-setup.ps1' } "
    "| Where-Object { Test-Path -LiteralPath $_ } "
    "| Select-Object -First 1; "
    "if ($script) { "
    "Start-Process -FilePath 'powershell.exe' "
    "-ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File',$script "
    "-Wait -NoNewWindow "
    "} else { "
    "New-Item -Path 'C:\\LobotomyOS' -ItemType Directory -Force | Out-Null; "
    "'ERROR: console-setup.ps1 was not found on any mounted drive.' "
    "| Out-File -FilePath 'C:\\LobotomyOS\\setup.log' -Encoding utf8 -Append "
    "}\""
)

_LABCONFIG_BYPASS_KEYS = (
    ("BypassTPMCheck", "Bypass Windows 11 TPM 2.0 requirement"),
    ("BypassSecureBootCheck", "Bypass Windows 11 Secure Boot requirement"),
    ("BypassRAMCheck", "Bypass Windows 11 minimum RAM requirement"),
    ("BypassStorageCheck", "Bypass Windows 11 minimum storage requirement"),
    ("BypassCPUCheck", "Bypass Windows 11 CPU compatibility check"),
)


def _qname(tag: str, namespace: str = UNATTEND_NS) -> str:
    return f"{{{namespace}}}{tag}"


def _add_text_element(parent: ET.Element, tag: str, text: str) -> ET.Element:
    elem = ET.SubElement(parent, _qname(tag))
    elem.text = text
    return elem


def _add_component(settings_elem: ET.Element, name: str) -> ET.Element:
    return ET.SubElement(
        settings_elem,
        _qname("component"),
        {
            "name": name,
            "processorArchitecture": "amd64",
            "publicKeyToken": MS_PUBLIC_KEY_TOKEN,
            "language": "neutral",
            "versionScope": "nonSxS",
        },
    )


def _add_windows_pe_pass(root: ET.Element, config: LobotomyConfig) -> None:
    """Add windowsPE pass for optional LabConfig TPM/RAM/SecureBoot bypasses."""
    if not config.bypass_tpm_checks:
        return

    settings = ET.SubElement(root, _qname("settings"), {"pass": "windowsPE"})
    setup_comp = _add_component(settings, "Microsoft-Windows-Setup")
    run_sync = ET.SubElement(setup_comp, _qname("RunSynchronous"))

    for order, (value_name, description) in enumerate(_LABCONFIG_BYPASS_KEYS, start=1):
        cmd = ET.SubElement(
            run_sync,
            _qname("RunSynchronousCommand"),
            {_qname("action", WCM_NS): "add"},
        )
        _add_text_element(cmd, "Order", str(order))
        _add_text_element(cmd, "Description", description)
        _add_text_element(
            cmd,
            "Path",
            f'reg.exe add "HKLM\\SYSTEM\\Setup\\LabConfig" /v {value_name} /t REG_DWORD /d 1 /f',
        )


def _add_specialize_pass(root: ET.Element) -> None:
    """Add specialize pass to set BypassNRO so offline local accounts are allowed."""
    settings = ET.SubElement(root, _qname("settings"), {"pass": "specialize"})
    deploy_comp = _add_component(settings, "Microsoft-Windows-Deployment")
    run_sync = ET.SubElement(deploy_comp, _qname("RunSynchronous"))

    cmd = ET.SubElement(
        run_sync,
        _qname("RunSynchronousCommand"),
        {_qname("action", WCM_NS): "add"},
    )
    _add_text_element(cmd, "Order", "1")
    _add_text_element(cmd, "Description", "Bypass Microsoft Account requirement (BypassNRO)")
    _add_text_element(
        cmd,
        "Path",
        'reg.exe add "HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\OOBE" '
        "/v BypassNRO /t REG_DWORD /d 1 /f",
    )


def _add_oobe_system_pass(root: ET.Element, config: LobotomyConfig) -> None:
    """Add oobeSystem pass for OOBE suppression, local account, AutoLogon, and FirstLogonCommands."""
    settings = ET.SubElement(root, _qname("settings"), {"pass": "oobeSystem"})
    shell_comp = _add_component(settings, "Microsoft-Windows-Shell-Setup")

    # Skip interactive OOBE screens and Microsoft Account prompts.
    oobe = ET.SubElement(shell_comp, _qname("OOBE"))
    _add_text_element(oobe, "HideEULAPage", "true")
    _add_text_element(oobe, "HideLocalAccountScreen", "true")
    _add_text_element(oobe, "HideOEMRegistrationScreen", "true")
    _add_text_element(oobe, "HideOnlineAccountScreens", "true")
    _add_text_element(oobe, "HideWirelessSetupInOOBE", "true")
    _add_text_element(oobe, "ProtectYourPC", "3")

    # Create local administrator account.
    user_accounts = ET.SubElement(shell_comp, _qname("UserAccounts"))
    local_accounts = ET.SubElement(user_accounts, _qname("LocalAccounts"))
    account = ET.SubElement(
        local_accounts,
        _qname("LocalAccount"),
        {_qname("action", WCM_NS): "add"},
    )
    _add_text_element(account, "Name", config.username)
    _add_text_element(account, "DisplayName", config.username)
    _add_text_element(account, "Group", "Administrators")
    password_elem = ET.SubElement(account, _qname("Password"))
    _add_text_element(password_elem, "Value", config.password)
    _add_text_element(password_elem, "PlainText", "true")

    # Configure automatic logon if enabled.
    if config.auto_login:
        auto_logon = ET.SubElement(shell_comp, _qname("AutoLogon"))
        _add_text_element(auto_logon, "Enabled", "true")
        _add_text_element(auto_logon, "LogonCount", "999999")
        _add_text_element(auto_logon, "Username", config.username)
        auto_pw = ET.SubElement(auto_logon, _qname("Password"))
        _add_text_element(auto_pw, "Value", config.password)
        _add_text_element(auto_pw, "PlainText", "true")

    # Execute console-setup.ps1 automatically on first logon.
    first_logon = ET.SubElement(shell_comp, _qname("FirstLogonCommands"))
    sync_cmd = ET.SubElement(
        first_logon,
        _qname("SynchronousCommand"),
        {_qname("action", WCM_NS): "add"},
    )
    _add_text_element(sync_cmd, "Order", "1")
    _add_text_element(sync_cmd, "Description", "Run LobotomyOS console-setup.ps1")
    _add_text_element(sync_cmd, "RequiresUserInput", "false")
    _add_text_element(sync_cmd, "CommandLine", FIRST_LOGON_COMMAND)


def _format_xml(root: ET.Element) -> str:
    """Serialize ElementTree root into clean, pretty-printed UTF-8 XML."""
    if hasattr(ET, "indent"):
        ET.indent(root, space="  ")
        raw = ET.tostring(
            root,
            encoding="utf-8",
            xml_declaration=True,
            short_empty_elements=False,
        ).decode("utf-8")
        # Normalize XML declaration quotes to match Windows WSIM conventions.
        raw = raw.replace(
            "<?xml version='1.0' encoding='utf-8'?>",
            '<?xml version="1.0" encoding="utf-8"?>',
            1,
        )
        return raw + "\n"

    raw = ET.tostring(root, encoding="utf-8")
    parsed = minidom.parseString(raw)
    return parsed.toprettyxml(indent="  ", encoding="utf-8").decode("utf-8")


def generate_autounattend_xml(config: LobotomyConfig) -> str:
    """Build and validate the Windows 11 autounattend.xml content.

    Raises:
        ValueError: If the provided configuration fails validation.
    """
    errors = validate_config(config)
    if errors:
        raise ValueError("Invalid configuration:\n- " + "\n- ".join(errors))

    root = ET.Element(_qname("unattend"))

    _add_windows_pe_pass(root, config)
    _add_specialize_pass(root)
    _add_oobe_system_pass(root, config)

    xml_output = _format_xml(root)

    # Self-check: ensure generated XML parses cleanly without errors.
    ET.fromstring(xml_output.encode("utf-8"))
    return xml_output
