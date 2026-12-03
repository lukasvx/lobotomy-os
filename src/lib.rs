//! LobotomyOS — Legal, open-source Windows 11 gaming console deployment kit builder.
//!
//! Generates validated `autounattend.xml` answer files, Windows PowerShell 5.1
//! `console-setup.ps1` first-boot automation scripts, JSON configuration presets,
//! and pure-Rust ISO 9660 + Joliet `kit.iso` images for VirtualBox testing.

pub mod config;
pub mod drive_utils;
pub mod iso_builder;
pub mod preset;
pub mod ps_generator;
pub mod usb_flasher;
pub mod xml_generator;

pub const APP_TITLE: &str = "LobotomyOS";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
