//! Pure-Rust ISO 9660 (ECMA-119) + Joliet (UCS-2 Level 3) image builder for LobotomyOS.
//!
//! Creates a standards-compliant `kit.iso` containing `autounattend.xml` and
//! `console-setup.ps1` at the root directory so VirtualBox, VMware, Hyper-V,
//! and QEMU users can test LobotomyOS without external ISO tools or modifying
//! the official Windows 11 ISO.

use crate::drive_utils::{encode_autounattend_bytes, encode_console_setup_bytes};
use chrono::{Datelike, Timelike, Utc};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const SECTOR_SIZE: usize = 2048;
pub const DEFAULT_VOLUME_ID: &str = "LOBOTOMYKIT";

/// An in-memory file entry to embed in the root of an ISO image.
#[derive(Debug, Clone)]
pub struct IsoInputFile<'a> {
    pub name: &'a str,
    pub data: &'a [u8],
}

/// Metadata returned after writing a `kit.iso` image to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsoBuildResult {
    pub iso_path: PathBuf,
    pub total_bytes: usize,
    pub total_sectors: u32,
    pub autounattend_bytes: usize,
    pub console_setup_bytes: usize,
}

#[derive(Debug, Error)]
pub enum IsoError {
    #[error("ISO image must contain at least one file.")]
    NoFiles,

    #[error("Invalid ISO file name: '{0}'")]
    InvalidFileName(String),

    #[error("Duplicate ISO file name: '{0}'")]
    DuplicateFileName(String),

    #[error("File '{0}' exceeds ISO 9660 32-bit size limit.")]
    FileTooLarge(String),

    #[error("I/O error writing ISO file: {0}")]
    Io(#[from] std::io::Error),
}

fn write_both_u16(buf: &mut [u8], val: u16) {
    buf[0..2].copy_from_slice(&val.to_le_bytes());
    buf[2..4].copy_from_slice(&val.to_be_bytes());
}

fn write_both_u32(buf: &mut [u8], val: u32) {
    buf[0..4].copy_from_slice(&val.to_le_bytes());
    buf[4..8].copy_from_slice(&val.to_be_bytes());
}

fn write_ascii_padded(dst: &mut [u8], text: &str) {
    dst.fill(b' ');
    for (slot, byte) in dst.iter_mut().zip(text.bytes()) {
        *slot = if byte.is_ascii() && !byte.is_ascii_control() {
            byte
        } else {
            b'_'
        };
    }
}

fn write_utf16be_padded(dst: &mut [u8], text: &str) {
    // Pad with UTF-16BE space (0x00, 0x20).
    for chunk in dst.as_chunks_mut::<2>().0 {
        chunk[0] = 0x00;
        chunk[1] = 0x20;
    }
    let mut offset = 0usize;
    for unit in text.encode_utf16() {
        if offset + 2 > dst.len() {
            break;
        }
        let be = unit.to_be_bytes();
        dst[offset] = be[0];
        dst[offset + 1] = be[1];
        offset += 2;
    }
}

fn sanitize_volume_id(volume_id: &str) -> String {
    let cleaned: String = volume_id
        .chars()
        .filter_map(|c| {
            if c.is_ascii_alphanumeric() {
                Some(c.to_ascii_uppercase())
            } else if c == '_' || c == '-' || c == ' ' {
                Some('_')
            } else {
                None
            }
        })
        .take(32)
        .collect();
    if cleaned.is_empty() {
        DEFAULT_VOLUME_ID.to_string()
    } else {
        cleaned
    }
}

/// Convert a filename to an ISO 9660 Level 2 compliant identifier with `;1` version suffix.
fn make_iso9660_identifier(name: &str) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(idx) if idx > 0 => (&name[..idx], Some(&name[idx + 1..])),
        _ => (name, None),
    };

    let clean_part = |s: &str, max_len: usize| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .take(max_len)
            .collect()
    };

    match ext {
        Some(e) => {
            let s = clean_part(stem, 24);
            let ex = clean_part(e, 6);
            format!("{s}.{ex};1")
        }
        None => format!("{};1", clean_part(stem, 30)),
    }
}

/// Convert a filename to a Joliet UTF-16BE identifier with `;1` version suffix.
fn make_joliet_identifier(name: &str) -> Vec<u8> {
    let with_ver = format!("{name};1");
    let mut out = Vec::with_capacity(with_ver.len() * 2);
    for unit in with_ver.encode_utf16() {
        out.extend_from_slice(&unit.to_be_bytes());
    }
    out
}

fn recording_datetime_7bytes() -> [u8; 7] {
    let now = Utc::now();
    let year = (now.year() - 1900).clamp(0, 255) as u8;
    [
        year,
        now.month() as u8,
        now.day() as u8,
        now.hour() as u8,
        now.minute() as u8,
        now.second() as u8,
        0, // UTC offset in 15-min intervals
    ]
}

fn dec_datetime_17bytes() -> [u8; 17] {
    let now = Utc::now();
    let s = format!(
        "{:04}{:02}{:02}{:02}{:02}{:02}00",
        now.year(),
        now.month(),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );
    let mut out = [b'0'; 17];
    out[0..16].copy_from_slice(&s.as_bytes()[0..16]);
    out[16] = 0; // UTC offset
    out
}

fn empty_dec_datetime_17bytes() -> [u8; 17] {
    let mut out = [b'0'; 17];
    out[16] = 0;
    out
}

/// Build a single ECMA-119 directory record (even byte length).
fn build_dir_record(
    lba: u32,
    size: u32,
    datetime: [u8; 7],
    flags: u8,
    identifier: &[u8],
) -> Vec<u8> {
    let id_len = identifier.len();
    let pad = usize::from(!(33 + id_len).is_multiple_of(2));
    let total_len = 33 + id_len + pad;
    debug_assert!(total_len <= 254 && total_len.is_multiple_of(2));

    let mut rec = vec![0u8; total_len];
    rec[0] = total_len as u8;
    rec[1] = 0; // Extended attribute record length
    write_both_u32(&mut rec[2..10], lba);
    write_both_u32(&mut rec[10..18], size);
    rec[18..25].copy_from_slice(&datetime);
    rec[25] = flags;
    rec[26] = 0; // File unit size
    rec[27] = 0; // Interleave gap size
    write_both_u16(&mut rec[28..32], 1); // Volume sequence number
    rec[32] = id_len as u8;
    rec[33..33 + id_len].copy_from_slice(identifier);
    rec
}

/// Pack directory records into 2048-byte sectors so no record crosses a sector boundary.
fn pack_directory_sectors(records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos_in_sector = 0usize;

    for rec in records {
        if pos_in_sector + rec.len() > SECTOR_SIZE {
            // Zero-pad remainder of current sector.
            out.resize(out.len() + (SECTOR_SIZE - pos_in_sector), 0);
            pos_in_sector = 0;
        }
        out.extend_from_slice(rec);
        pos_in_sector += rec.len();
    }

    if out.is_empty() || pos_in_sector != 0 {
        let remainder = if out.is_empty() {
            SECTOR_SIZE
        } else {
            SECTOR_SIZE - pos_in_sector
        };
        out.resize(out.len() + remainder, 0);
    }

    out
}

fn build_path_table_sector(root_lba: u32, big_endian: bool) -> [u8; SECTOR_SIZE] {
    let mut sector = [0u8; SECTOR_SIZE];
    sector[0] = 1; // Length of directory identifier
    sector[1] = 0; // Extended attribute record length
    if big_endian {
        sector[2..6].copy_from_slice(&root_lba.to_be_bytes());
        sector[6..8].copy_from_slice(&1u16.to_be_bytes());
    } else {
        sector[2..6].copy_from_slice(&root_lba.to_le_bytes());
        sector[6..8].copy_from_slice(&1u16.to_le_bytes());
    }
    sector[8] = 0x00; // Root directory identifier
    sector[9] = 0x00; // Padding byte (LEN_DI is odd)
    sector
}

fn sectors_for_bytes(len: usize) -> u32 {
    if len == 0 {
        1
    } else {
        len.div_ceil(SECTOR_SIZE) as u32
    }
}

/// Build an in-memory ISO 9660 + Joliet image containing the provided root files.
pub fn build_iso_image(volume_id: &str, files: &[IsoInputFile<'_>]) -> Result<Vec<u8>, IsoError> {
    if files.is_empty() {
        return Err(IsoError::NoFiles);
    }

    // Validate filenames and uniqueness (both case-insensitive Joliet names and mangled ISO 9660 names).
    // Joliet Level 3 uses UCS-2 (BMP-only, 2 bytes/char) with a 64-character identifier limit
    // including the ";1" version suffix (at most 62 UCS-2 characters before ";1").
    let mut seen_lower = std::collections::HashSet::new();
    let mut seen_iso9660 = std::collections::HashSet::new();
    for f in files {
        if f.name.is_empty()
            || f.name == "."
            || f.name == ".."
            || f.name.contains('/')
            || f.name.contains('\\')
            || f.name.contains(';')
            || f.name.contains('*')
            || f.name.contains('?')
            || f.name.contains(':')
            || f.name
                .chars()
                .any(|c| c.is_control() || (c as u32) > 0xFFFF)
            || f.name.encode_utf16().count() > 62
        {
            return Err(IsoError::InvalidFileName(f.name.to_string()));
        }
        if !seen_lower.insert(f.name.to_lowercase()) {
            return Err(IsoError::DuplicateFileName(f.name.to_string()));
        }
        let iso_id = make_iso9660_identifier(f.name);
        if !seen_iso9660.insert(iso_id) {
            return Err(IsoError::DuplicateFileName(f.name.to_string()));
        }
        if u32::try_from(f.data.len()).is_err() {
            return Err(IsoError::FileTooLarge(f.name.to_string()));
        }
    }

    let clean_vol = sanitize_volume_id(volume_id);
    let rec_time = recording_datetime_7bytes();
    let dec_time = dec_datetime_17bytes();
    let empty_time = empty_dec_datetime_17bytes();

    // Fixed metadata layout:
    // Sectors 0..16 : System Area (zeros)
    // Sector 16     : Primary Volume Descriptor (PVD)
    // Sector 17     : Supplementary Volume Descriptor (SVD - Joliet Level 3)
    // Sector 18     : Volume Descriptor Set Terminator
    // Sector 19     : PVD Type-L Path Table (10 bytes)
    // Sector 20     : PVD Type-M Path Table (10 bytes)
    // Sector 21     : SVD Type-L Path Table (10 bytes)
    // Sector 22     : SVD Type-M Path Table (10 bytes)
    // Sector 23..   : PVD Root Directory, SVD Root Directory, then file extents
    const PVD_L_PATH_LBA: u32 = 19;
    const PVD_M_PATH_LBA: u32 = 20;
    const SVD_L_PATH_LBA: u32 = 21;
    const SVD_M_PATH_LBA: u32 = 22;
    const PVD_ROOT_LBA: u32 = 23;
    const PATH_TABLE_SIZE: u32 = 10;

    // Pre-calculate directory sector counts by packing placeholder records first.
    let mut iso_entries: Vec<(Vec<u8>, usize)> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (make_iso9660_identifier(f.name).into_bytes(), i))
        .collect();
    iso_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut joliet_entries: Vec<(Vec<u8>, usize)> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (make_joliet_identifier(f.name), i))
        .collect();
    joliet_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let placeholder_dot = build_dir_record(0, SECTOR_SIZE as u32, rec_time, 0x02, &[0x00]);
    let placeholder_dotdot = build_dir_record(0, SECTOR_SIZE as u32, rec_time, 0x02, &[0x01]);

    let mut pvd_placeholder_recs = vec![placeholder_dot.clone(), placeholder_dotdot.clone()];
    for (id, idx) in &iso_entries {
        pvd_placeholder_recs.push(build_dir_record(
            0,
            files[*idx].data.len() as u32,
            rec_time,
            0x00,
            id,
        ));
    }
    let pvd_dir_sectors = sectors_for_bytes(pack_directory_sectors(&pvd_placeholder_recs).len());
    let pvd_dir_size = pvd_dir_sectors * SECTOR_SIZE as u32;

    let svd_root_lba = PVD_ROOT_LBA + pvd_dir_sectors;

    let mut svd_placeholder_recs = vec![placeholder_dot, placeholder_dotdot];
    for (id, idx) in &joliet_entries {
        svd_placeholder_recs.push(build_dir_record(
            0,
            files[*idx].data.len() as u32,
            rec_time,
            0x00,
            id,
        ));
    }
    let svd_dir_sectors = sectors_for_bytes(pack_directory_sectors(&svd_placeholder_recs).len());
    let svd_dir_size = svd_dir_sectors * SECTOR_SIZE as u32;

    // Assign file extent LBAs starting immediately after SVD Root Directory.
    let mut next_lba = svd_root_lba + svd_dir_sectors;
    let mut file_lbas = vec![0u32; files.len()];
    for (idx, f) in files.iter().enumerate() {
        file_lbas[idx] = next_lba;
        next_lba = next_lba
            .checked_add(sectors_for_bytes(f.data.len()))
            .ok_or_else(|| IsoError::FileTooLarge(f.name.to_string()))?;
    }
    let total_sectors = next_lba;

    // Build final PVD root directory records.
    let pvd_root_dot = build_dir_record(PVD_ROOT_LBA, pvd_dir_size, rec_time, 0x02, &[0x00]);
    let pvd_root_dotdot = build_dir_record(PVD_ROOT_LBA, pvd_dir_size, rec_time, 0x02, &[0x01]);
    let mut pvd_records = vec![pvd_root_dot.clone(), pvd_root_dotdot];
    for (id, idx) in &iso_entries {
        pvd_records.push(build_dir_record(
            file_lbas[*idx],
            files[*idx].data.len() as u32,
            rec_time,
            0x00,
            id,
        ));
    }
    let pvd_dir_bytes = pack_directory_sectors(&pvd_records);

    // Build final SVD (Joliet) root directory records.
    let svd_root_dot = build_dir_record(svd_root_lba, svd_dir_size, rec_time, 0x02, &[0x00]);
    let svd_root_dotdot = build_dir_record(svd_root_lba, svd_dir_size, rec_time, 0x02, &[0x01]);
    let mut svd_records = vec![svd_root_dot.clone(), svd_root_dotdot];
    for (id, idx) in &joliet_entries {
        svd_records.push(build_dir_record(
            file_lbas[*idx],
            files[*idx].data.len() as u32,
            rec_time,
            0x00,
            id,
        ));
    }
    let svd_dir_bytes = pack_directory_sectors(&svd_records);

    // Sector 16: Primary Volume Descriptor (PVD)
    let mut pvd = [0u8; SECTOR_SIZE];
    pvd[0] = 0x01;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 0x01;
    write_ascii_padded(&mut pvd[8..40], "LOBOTOMYOS");
    write_ascii_padded(&mut pvd[40..72], &clean_vol);
    write_both_u32(&mut pvd[80..88], total_sectors);
    write_both_u16(&mut pvd[120..124], 1);
    write_both_u16(&mut pvd[124..128], 1);
    write_both_u16(&mut pvd[128..132], SECTOR_SIZE as u16);
    write_both_u32(&mut pvd[132..140], PATH_TABLE_SIZE);
    pvd[140..144].copy_from_slice(&PVD_L_PATH_LBA.to_le_bytes());
    pvd[148..152].copy_from_slice(&PVD_M_PATH_LBA.to_be_bytes());
    pvd[156..190].copy_from_slice(&pvd_root_dot[0..34]);
    write_ascii_padded(&mut pvd[190..318], "");
    write_ascii_padded(&mut pvd[318..446], "LOBOTOMYOS");
    write_ascii_padded(&mut pvd[446..574], "LOBOTOMYOS KIT BUILDER");
    write_ascii_padded(&mut pvd[574..702], "LOBOTOMYOS");
    write_ascii_padded(&mut pvd[702..739], "");
    write_ascii_padded(&mut pvd[739..776], "");
    write_ascii_padded(&mut pvd[776..813], "");
    pvd[813..830].copy_from_slice(&dec_time);
    pvd[830..847].copy_from_slice(&dec_time);
    pvd[847..864].copy_from_slice(&empty_time);
    pvd[864..881].copy_from_slice(&empty_time);
    pvd[881] = 0x01;

    // Sector 17: Supplementary Volume Descriptor (Joliet UCS-2 Level 3)
    let mut svd = [0u8; SECTOR_SIZE];
    svd[0] = 0x02;
    svd[1..6].copy_from_slice(b"CD001");
    svd[6] = 0x01;
    write_utf16be_padded(&mut svd[8..40], "LobotomyOS");
    write_utf16be_padded(&mut svd[40..72], &clean_vol);
    write_both_u32(&mut svd[80..88], total_sectors);
    // Joliet UCS-2 Level 3 escape sequence: %/E (padded with zeros)
    svd[88..91].copy_from_slice(&[0x25, 0x2F, 0x45]);
    write_both_u16(&mut svd[120..124], 1);
    write_both_u16(&mut svd[124..128], 1);
    write_both_u16(&mut svd[128..132], SECTOR_SIZE as u16);
    write_both_u32(&mut svd[132..140], PATH_TABLE_SIZE);
    svd[140..144].copy_from_slice(&SVD_L_PATH_LBA.to_le_bytes());
    svd[148..152].copy_from_slice(&SVD_M_PATH_LBA.to_be_bytes());
    svd[156..190].copy_from_slice(&svd_root_dot[0..34]);
    write_utf16be_padded(&mut svd[190..318], "");
    write_utf16be_padded(&mut svd[318..446], "LobotomyOS");
    write_utf16be_padded(&mut svd[446..574], "LobotomyOS Kit Builder");
    write_utf16be_padded(&mut svd[574..702], "LobotomyOS");
    write_utf16be_padded(&mut svd[702..739], "");
    write_utf16be_padded(&mut svd[739..776], "");
    write_utf16be_padded(&mut svd[776..813], "");
    svd[813..830].copy_from_slice(&dec_time);
    svd[830..847].copy_from_slice(&dec_time);
    svd[847..864].copy_from_slice(&empty_time);
    svd[864..881].copy_from_slice(&empty_time);
    svd[881] = 0x01;

    // Sector 18: Volume Descriptor Set Terminator
    let mut term = [0u8; SECTOR_SIZE];
    term[0] = 0xFF;
    term[1..6].copy_from_slice(b"CD001");
    term[6] = 0x01;

    // Assemble complete ISO image
    let mut image = Vec::with_capacity(total_sectors as usize * SECTOR_SIZE);
    // Sectors 0..16: System Area
    image.resize(16 * SECTOR_SIZE, 0);
    // Sectors 16..19: Volume Descriptors
    image.extend_from_slice(&pvd);
    image.extend_from_slice(&svd);
    image.extend_from_slice(&term);
    // Sectors 19..23: Path Tables
    image.extend_from_slice(&build_path_table_sector(PVD_ROOT_LBA, false));
    image.extend_from_slice(&build_path_table_sector(PVD_ROOT_LBA, true));
    image.extend_from_slice(&build_path_table_sector(svd_root_lba, false));
    image.extend_from_slice(&build_path_table_sector(svd_root_lba, true));
    // Root directories
    image.extend_from_slice(&pvd_dir_bytes);
    image.extend_from_slice(&svd_dir_bytes);

    // File data extents (sector-aligned)
    for f in files {
        image.extend_from_slice(f.data);
        let rem = f.data.len() % SECTOR_SIZE;
        if f.data.is_empty() {
            image.resize(image.len() + SECTOR_SIZE, 0);
        } else if rem != 0 {
            image.resize(image.len() + (SECTOR_SIZE - rem), 0);
        }
    }

    debug_assert_eq!(image.len(), total_sectors as usize * SECTOR_SIZE);
    Ok(image)
}

/// Write a ready-to-mount VirtualBox `kit.iso` containing `autounattend.xml`
/// and `console-setup.ps1` at the root directory.
pub fn write_kit_iso(
    iso_path: &Path,
    xml_content: &str,
    ps_content: &str,
) -> Result<IsoBuildResult, IsoError> {
    if let Some(parent) = iso_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let xml_bytes = encode_autounattend_bytes(xml_content);
    let ps_bytes = encode_console_setup_bytes(ps_content);

    let files = [
        IsoInputFile {
            name: "autounattend.xml",
            data: &xml_bytes,
        },
        IsoInputFile {
            name: "console-setup.ps1",
            data: &ps_bytes,
        },
    ];

    let iso_bytes = build_iso_image(DEFAULT_VOLUME_ID, &files)?;
    fs::write(iso_path, &iso_bytes)?;

    Ok(IsoBuildResult {
        iso_path: iso_path.to_path_buf(),
        total_bytes: iso_bytes.len(),
        total_sectors: (iso_bytes.len() / SECTOR_SIZE) as u32,
        autounattend_bytes: xml_bytes.len(),
        console_setup_bytes: ps_bytes.len(),
    })
}
