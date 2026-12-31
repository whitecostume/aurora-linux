use super::*;
use std::io::Write;

fn make_valid_sqfs_superblock(bytes_used: u64) -> [u8; 96] {
    let mut block = [0u8; 96];
    block[0..4].copy_from_slice(b"hsqs");
    block[4..8].copy_from_slice(&42u32.to_le_bytes()); // inodes
    block[12..16].copy_from_slice(&(131072u32).to_le_bytes()); // block_size = 1<<17
    block[20..22].copy_from_slice(&4u16.to_le_bytes()); // xz
    block[22..24].copy_from_slice(&17u16.to_le_bytes()); // block_log
    block[28..30].copy_from_slice(&4u16.to_le_bytes()); // major
    block[30..32].copy_from_slice(&0u16.to_le_bytes()); // minor
    block[40..48].copy_from_slice(&bytes_used.to_le_bytes());
    block
}

fn make_valid_dwarfs_header(payload_size: u64) -> [u8; 64] {
    let mut block = [0u8; 64];
    block[0..6].copy_from_slice(b"DWARFS");
    block[6] = 2; // major
    block[7] = 5; // minor
    block[48..52].copy_from_slice(&0u32.to_le_bytes()); // section_number = 0
    block[52..54].copy_from_slice(&0u16.to_le_bytes()); // BLOCK
    block[54..56].copy_from_slice(&2u16.to_le_bytes()); // ZSTD
    block[56..64].copy_from_slice(&payload_size.to_le_bytes());
    block
}

fn make_type2_elf(elf_size: usize) -> Vec<u8> {
    let mut data = vec![0u8; elf_size];
    // Type 2 64-bit LE ELF header whose section table ends at `elf_size`.
    data[0..4].copy_from_slice(b"\x7fELF");
    data[4] = 2; // 64-bit
    data[5] = 1; // LE
    data[6] = 1; // version
    data[8..11].copy_from_slice(b"AI\x02");
    data[40..48].copy_from_slice(&((elf_size - 64) as u64).to_le_bytes()); // e_shoff
    data[58..60].copy_from_slice(&64u16.to_le_bytes()); // e_shentsize
    data[60..62].copy_from_slice(&1u16.to_le_bytes()); // e_shnum
    data
}

#[test]
fn payload_location_skips_false_positive_hsqs_inside_elf_runtime() {
    let mut file = tempfile::tempfile().unwrap();
    let elf_size: usize = 4096;
    let mut data = make_type2_elf(elf_size);

    // Plant a decoy `hsqs` inside the ELF runtime that passes the old
    // weak `major == 4 && used >= 96` check (as seen in type2-runtime).
    let decoy = 512;
    data[decoy..decoy + 4].copy_from_slice(b"hsqs");
    data[decoy + 28..decoy + 30].copy_from_slice(&4u16.to_le_bytes());
    data[decoy + 40..decoy + 48].copy_from_slice(&1024u64.to_le_bytes());

    // Real SquashFS superblock at `elf_size`.
    let mut payload = vec![0u8; 512];
    payload[0..96].copy_from_slice(&make_valid_sqfs_superblock(512));
    data.extend_from_slice(&payload);

    file.write_all(&data).unwrap();
    file.sync_all().unwrap();
    let mut reader = file.try_clone().unwrap();
    use std::io::Seek;
    reader.seek(std::io::SeekFrom::Start(0)).unwrap();
    assert_eq!(
        payload_location(&mut reader).unwrap(),
        PayloadLocation {
            kind: PayloadKind::SquashFs,
            offset: elf_size as u64,
        }
    );
}

#[test]
fn payload_location_detects_dwarfs_and_skips_env_strings_in_uruntime() {
    let mut file = tempfile::tempfile().unwrap();
    let elf_size: usize = 4096;
    let mut data = make_type2_elf(elf_size);

    // Plant uruntime env-var strings (`DWARFS_BLOCKSIZE`) and a decoy `hsqs`
    // string inside the ELF runtime before `elf_end`.
    let env_str = b"DWARFS_BLOCKSIZE=512K";
    data[800..800 + env_str.len()].copy_from_slice(env_str);
    data[1200..1204].copy_from_slice(b"hsqs");

    // Real DwarFS v2.5 section 0 header at `elf_size`.
    let mut payload = vec![0u8; 256];
    payload[0..64].copy_from_slice(&make_valid_dwarfs_header(192));
    data.extend_from_slice(&payload);

    file.write_all(&data).unwrap();
    file.sync_all().unwrap();
    let mut reader = file.try_clone().unwrap();
    use std::io::Seek;
    reader.seek(std::io::SeekFrom::Start(0)).unwrap();
    assert_eq!(
        payload_location(&mut reader).unwrap(),
        PayloadLocation {
            kind: PayloadKind::DwarFs,
            offset: elf_size as u64,
        }
    );
}

#[test]
fn metadata_path_matcher_filters_exact_depth_and_globs() {
    assert!(path_matches_pattern("foo.desktop", "*.desktop"));
    assert!(!path_matches_pattern("a/foo.desktop", "*.desktop"));
    assert!(path_matches_pattern(
        "usr/share/icons/hicolor/256x256/apps/app.png",
        "usr/share/icons/*/*/apps/*.png"
    ));
    assert!(path_matches_pattern(".DirIcon", ".DirIcon"));
    assert!(!path_matches_pattern(
        "usr/share/icons/hicolor/256x256/apps/app.xpm",
        "usr/share/icons/*/*/apps/*.png"
    ));
    assert!(dir_could_match_pattern(
        "usr/share/icons",
        "usr/share/icons/*/*/apps/*.png"
    ));
    assert!(dir_could_match_pattern(
        "usr/share/icons/hicolor/256x256/apps",
        "usr/share/icons/*/*/apps/*.png"
    ));
    assert!(!dir_could_match_pattern(
        "usr/lib",
        "usr/share/icons/*/*/apps/*.png"
    ));
    assert!(!dir_could_match_pattern("usr", "*.desktop"));
}
