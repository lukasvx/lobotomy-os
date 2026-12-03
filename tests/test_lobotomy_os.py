"""Automated verification tests for LobotomyOS."""

from __future__ import annotations

import itertools
from pathlib import Path
import py_compile
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET

PROJECT_ROOT = Path(__file__).resolve().parent.parent
if str(PROJECT_ROOT) not in sys.path:
    sys.path.insert(0, str(PROJECT_ROOT))

from config import ConsoleLauncher, LobotomyConfig, validate_config, validate_username
from drive_utils import (
    check_windows_installer_media,
    detect_windows_install_usbs,
    write_deployment_kit,
)
from ps_generator import (
    BLOATWARE_APPX_PATTERNS,
    PROTECTED_APPX_NAMES,
    escape_ps_single_quoted,
    generate_console_setup_ps1,
)
from xml_generator import UNATTEND_NS, generate_autounattend_xml

NS = {"u": UNATTEND_NS}


def _assert_powershell_syntax_valid(script_text: str) -> None:
    """Validate PowerShell syntax using the real Windows PowerShell 5.1 AST parser."""
    if sys.platform != "win32":
        return

    with tempfile.NamedTemporaryFile("w", suffix=".ps1", delete=False, encoding="utf-8-sig") as tmp:
        tmp.write(script_text)
        tmp_path = Path(tmp.name)

    try:
        ps_check = (
            "$tokens = $null; $errors = $null; "
            f"[void][System.Management.Automation.Language.Parser]::ParseFile('{tmp_path}', [ref]$tokens, [ref]$errors); "
            "if ($errors -and $errors.Count -gt 0) { "
            "  $errors | ForEach-Object { Write-Error ($_.Extent.StartLineNumber.ToString() + ': ' + $_.Message) }; "
            "  exit 1 "
            "}"
        )
        proc = subprocess.run(
            ["powershell.exe", "-NoProfile", "-Command", ps_check],
            capture_output=True,
            text=True,
            check=False,
        )
        if proc.returncode != 0:
            raise AssertionError(f"PowerShell syntax error:\n{proc.stdout}\n{proc.stderr}")
    finally:
        tmp_path.unlink(missing_ok=True)


class TestConfigValidation(unittest.TestCase):
    def test_valid_usernames(self) -> None:
        for name in ("Console", "Player1", "O'Brien", "Gamer_2026", "$Console"):
            self.assertEqual(validate_username(name), [], f"Expected valid username: {name}")

    def test_invalid_usernames(self) -> None:
        invalid_cases = [
            "",
            "   ",
            " Leading",
            "Trailing ",
            "A" * 21,
            "Bad/Name",
            "Bad:Name",
            "Bad@Name",
            "...",
            "User.",
            "Administrator",
            "CON",
            "User\nName",
        ]
        for bad in invalid_cases:
            self.assertTrue(validate_username(bad), f"Expected validation failure for: {bad!r}")

    def test_control_char_in_password_rejected(self) -> None:
        cfg = LobotomyConfig(username="Console", password="ok\nnewline")
        self.assertTrue(validate_config(cfg))


class TestXmlGenerator(unittest.TestCase):
    def test_default_xml_structure_and_escaping(self) -> None:
        cfg = LobotomyConfig(
            username="O'Brien",
            password='P&ss<word>"123\'',
            auto_login=True,
            bypass_tpm_checks=False,
        )
        xml_text = generate_autounattend_xml(cfg)
        root = ET.fromstring(xml_text.encode("utf-8"))

        # No windowsPE pass when bypass_tpm_checks is False
        passes = [el.attrib.get("pass") for el in root.findall("u:settings", NS)]
        self.assertEqual(passes, ["specialize", "oobeSystem"])

        # BypassNRO present
        self.assertIn("BypassNRO", xml_text)

        # User account & password round-trip cleanly through XML escaping
        name_el = root.find(".//u:LocalAccount/u:Name", NS)
        pw_el = root.find(".//u:LocalAccount/u:Password/u:Value", NS)
        self.assertIsNotNone(name_el)
        self.assertIsNotNone(pw_el)
        self.assertEqual(name_el.text, "O'Brien")
        self.assertEqual(pw_el.text, 'P&ss<word>"123\'')

        # AutoLogon enabled
        auto_user = root.find(".//u:AutoLogon/u:Username", NS)
        self.assertIsNotNone(auto_user)
        self.assertEqual(auto_user.text, "O'Brien")

        # FirstLogonCommands executes console-setup.ps1 with ExecutionPolicy Bypass
        cmd_el = root.find(".//u:FirstLogonCommands/u:SynchronousCommand/u:CommandLine", NS)
        self.assertIsNotNone(cmd_el)
        assert cmd_el is not None and cmd_el.text is not None
        self.assertIn("console-setup.ps1", cmd_el.text)
        self.assertIn("-ExecutionPolicy Bypass", cmd_el.text)

        # Extract embedded -Command payload and validate PowerShell syntax
        marker = '-Command "'
        self.assertIn(marker, cmd_el.text)
        inner_ps = cmd_el.text.split(marker, 1)[1].rstrip('"')
        _assert_powershell_syntax_valid(inner_ps)

    def test_tpm_bypass_and_no_autologin(self) -> None:
        cfg = LobotomyConfig(
            username="Console",
            password="",
            auto_login=False,
            bypass_tpm_checks=True,
        )
        xml_text = generate_autounattend_xml(cfg)
        root = ET.fromstring(xml_text.encode("utf-8"))

        passes = [el.attrib.get("pass") for el in root.findall("u:settings", NS)]
        self.assertEqual(passes, ["windowsPE", "specialize", "oobeSystem"])
        self.assertIn("BypassTPMCheck", xml_text)
        self.assertIn("BypassSecureBootCheck", xml_text)
        self.assertIn("BypassRAMCheck", xml_text)
        self.assertIsNone(root.find(".//u:AutoLogon", NS))


class TestPsGenerator(unittest.TestCase):
    def test_escape_ps_single_quoted(self) -> None:
        self.assertEqual(escape_ps_single_quoted("O'Brien's"), "O''Brien''s")

    def test_protected_packages_not_in_bloat_targets(self) -> None:
        for protected in PROTECTED_APPX_NAMES:
            for target in BLOATWARE_APPX_PATTERNS:
                self.assertNotIn(
                    protected.lower(),
                    target.lower(),
                    f"Protected package {protected} overlapped with bloat target {target}",
                )

    def test_all_config_combinations_parse_cleanly_in_powershell(self) -> None:
        for launcher, shell_replace, fallback in itertools.product(
            ConsoleLauncher, (True, False), (True, False)
        ):
            cfg = LobotomyConfig(
                username="O'Brien$1`x",
                password="",
                auto_login=True,
                launcher=launcher,
                shell_replacement=shell_replace,
                remove_bloatware=True,
                disable_telemetry=True,
                disable_gamedvr=True,
                high_performance_power=True,
                bypass_tpm_checks=False,
                emergency_fallback=fallback,
            )
            script = generate_console_setup_ps1(cfg)
            self.assertIn(r"C:\LobotomyOS", script)
            self.assertIn("setup.log", script)
            self.assertIn("Microsoft.VCRedist.2015+.x64", script)
            self.assertIn("Microsoft.VCRedist.2015+.x86", script)

            if launcher == ConsoleLauncher.PLAYNITE:
                self.assertIn("Playnite.Playnite", script)
                self.assertIn("Playnite.FullscreenApp.exe", script)
            elif launcher == ConsoleLauncher.STEAM:
                self.assertIn("Valve.Steam", script)
                self.assertIn("-tenfoot", script)

            if cfg.effective_shell_replacement():
                self.assertIn("Winlogon", script)
                self.assertIn("restore-desktop.ps1", script)

            if fallback:
                self.assertIn("LobotomyOS-EmergencyFallback", script)
                self.assertIn("VK_E = 0x45", script)
            else:
                self.assertNotIn("LobotomyOS-EmergencyFallback", script)

            _assert_powershell_syntax_valid(script)

    def test_all_tweaks_disabled_parses_cleanly(self) -> None:
        cfg = LobotomyConfig(
            username="MinimalUser",
            launcher=ConsoleLauncher.DESKTOP,
            shell_replacement=False,
            remove_bloatware=False,
            disable_telemetry=False,
            disable_gamedvr=False,
            high_performance_power=False,
            emergency_fallback=False,
        )
        script = generate_console_setup_ps1(cfg)
        _assert_powershell_syntax_valid(script)

    def test_embedded_emergency_fallback_script_and_csharp_compile(self) -> None:
        if sys.platform != "win32":
            return
        cfg = LobotomyConfig(username="Console", emergency_fallback=True)
        script = generate_console_setup_ps1(cfg)
        start_marker = "$FallbackScriptContent = @'\n"
        end_marker = "\n'@\n\ntry {"
        self.assertIn(start_marker, script)
        self.assertIn(end_marker, script)

        fallback_ps = script.split(start_marker, 1)[1].split(end_marker, 1)[0]
        _assert_powershell_syntax_valid(fallback_ps)

        # Compile the C# Win32 RegisterHotKey class via Add-Type without running Application.Run()
        csharp_code = fallback_ps.split('$csharpCode = @"\n', 1)[1].split('\n"@', 1)[0]
        compile_script = (
            "Add-Type -AssemblyName System.Windows.Forms\n"
            '$code = @"\n'
            f"{csharp_code}\n"
            '"@\n'
            "Add-Type -TypeDefinition $code -ReferencedAssemblies System.Windows.Forms\n"
            "Write-Output 'CSHARP_COMPILE_OK'\n"
        )
        with tempfile.NamedTemporaryFile("w", suffix=".ps1", delete=False, encoding="utf-8-sig") as tmp:
            tmp.write(compile_script)
            tmp_path = Path(tmp.name)
        try:
            proc = subprocess.run(
                ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(tmp_path)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, f"C# compile failed:\n{proc.stdout}\n{proc.stderr}")
            self.assertIn("CSHARP_COMPILE_OK", proc.stdout)
        finally:
            tmp_path.unlink(missing_ok=True)


class TestDriveUtilsAndModules(unittest.TestCase):
    def test_check_windows_installer_media(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.assertIsNone(check_windows_installer_media(root))

            sources = root / "sources"
            sources.mkdir()
            esd = sources / "install.esd"
            esd.write_bytes(b"mock")
            self.assertEqual(check_windows_installer_media(root), r"sources\install.esd")

            wim = sources / "install.wim"
            wim.write_bytes(b"mock")
            self.assertEqual(check_windows_installer_media(root), r"sources\install.wim")

    def test_write_deployment_kit_encodings_and_crlf(self) -> None:
        cfg = LobotomyConfig(username="Console")
        xml_text = generate_autounattend_xml(cfg)
        ps_text = generate_console_setup_ps1(cfg)

        with tempfile.TemporaryDirectory() as tmp:
            res = write_deployment_kit(Path(tmp), xml_text, ps_text)
            self.assertTrue(res.autounattend_path.is_file())
            self.assertTrue(res.console_setup_path.is_file())

            xml_raw = res.autounattend_path.read_bytes()
            ps_raw = res.console_setup_path.read_bytes()

            # autounattend.xml: UTF-8 without BOM
            self.assertFalse(xml_raw.startswith(b"\xef\xbb\xbf"))
            self.assertIn(b"\r\n", xml_raw)

            # console-setup.ps1: UTF-8 with BOM for Windows PowerShell 5.1
            self.assertTrue(ps_raw.startswith(b"\xef\xbb\xbf"))
            self.assertIn(b"\r\n", ps_raw)

    def test_detect_windows_install_usbs_runs_safely(self) -> None:
        verified, unverified = detect_windows_install_usbs()
        self.assertIsInstance(verified, list)
        self.assertIsInstance(unverified, list)

    def test_all_python_modules_compile(self) -> None:
        for filename in ("config.py", "xml_generator.py", "ps_generator.py", "drive_utils.py", "main.py"):
            py_compile.compile(str(PROJECT_ROOT / filename), doraise=True)


if __name__ == "__main__":
    unittest.main(verbosity=2)
