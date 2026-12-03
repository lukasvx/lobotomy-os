"""Configuration data model and input validation for LobotomyOS."""

from __future__ import annotations

from dataclasses import dataclass
from enum import Enum
import re


class ConsoleLauncher(str, Enum):
    """Supported primary console shell launchers."""

    PLAYNITE = "Playnite Fullscreen"
    STEAM = "Steam Big Picture"
    DESKTOP = "Standard Desktop"


# Windows disallows these characters in local usernames.
_ILLEGAL_USERNAME_CHARS = set(r'\/"[]:|<>+=;,?*@')

# Reserved Windows device names and built-in account names.
_RESERVED_USERNAMES = {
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
}

_CONTROL_CHAR_RE = re.compile(r"[\x00-\x1f\x7f]")


@dataclass(frozen=True)
class LobotomyConfig:
    """Validated user configuration for generating a LobotomyOS deployment kit."""

    username: str
    password: str = ""
    auto_login: bool = True
    launcher: ConsoleLauncher = ConsoleLauncher.PLAYNITE
    shell_replacement: bool = True
    remove_bloatware: bool = True
    disable_telemetry: bool = True
    disable_gamedvr: bool = True
    high_performance_power: bool = True
    bypass_tpm_checks: bool = False
    emergency_fallback: bool = True

    def effective_shell_replacement(self) -> bool:
        """Return True only when shell replacement applies to a non-desktop launcher."""
        return self.shell_replacement and self.launcher != ConsoleLauncher.DESKTOP


def validate_username(username: str) -> list[str]:
    """Validate a Windows local account username and return a list of error messages."""
    errors: list[str] = []

    if not username or not username.strip():
        return ["Username is required."]

    if username != username.strip():
        errors.append("Username must not start or end with spaces.")

    if len(username) > 20:
        errors.append("Username must be 20 characters or fewer (Windows NetBIOS limit).")

    if _CONTROL_CHAR_RE.search(username):
        errors.append("Username must not contain control characters.")

    bad_chars = sorted({ch for ch in username if ch in _ILLEGAL_USERNAME_CHARS})
    if bad_chars:
        joined = " ".join(bad_chars)
        errors.append(f"Username contains disallowed Windows characters: {joined}")

    if set(username) <= {".", " "}:
        errors.append("Username cannot consist solely of periods or spaces.")

    if username.endswith("."):
        errors.append("Username must not end with a period.")

    if username.lower() in _RESERVED_USERNAMES:
        errors.append(f"'{username}' is a reserved Windows account or device name.")

    return errors


def validate_password(password: str) -> list[str]:
    """Validate an optional Windows local account password."""
    errors: list[str] = []
    if len(password) > 127:
        errors.append("Password must be 127 characters or fewer.")
    if _CONTROL_CHAR_RE.search(password):
        errors.append("Password must not contain control characters (e.g., newlines or tabs).")
    return errors


def validate_config(config: LobotomyConfig) -> list[str]:
    """Validate the full LobotomyConfig and return all human-readable errors."""
    errors: list[str] = []
    errors.extend(validate_username(config.username))
    errors.extend(validate_password(config.password))

    if not isinstance(config.launcher, ConsoleLauncher):
        errors.append("Invalid console launcher selection.")

    return errors
