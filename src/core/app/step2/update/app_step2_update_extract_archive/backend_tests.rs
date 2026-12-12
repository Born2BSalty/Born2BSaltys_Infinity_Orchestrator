use super::staging_tests::{job, write_zip};
use super::*;
use crate::mods::{Fixture, StagingJob, member_destination};

const INERT: &[u8] = b"inert archive fixture bytes\n";
const EXISTING_RAR: &[u8] = include_bytes!("test_data/rar-single-file.rar");

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn rar_block(output: &mut Vec<u8>, body: &[u8]) {
    output.extend_from_slice(&crc32(body).to_le_bytes()[..2]);
    output.extend_from_slice(body);
}

fn stored_rar(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = b"Rar!\x1a\x07\0".to_vec();
    rar_block(&mut archive, &[0x73, 0, 0, 13, 0, 0, 0, 0, 0, 0, 0]);
    for (name, bytes) in members {
        let name = name.as_bytes();
        let size = u32::try_from(bytes.len()).unwrap();
        let mut header = vec![0x74, 0, 0x80];
        header.extend_from_slice(&u16::try_from(32 + name.len()).unwrap().to_le_bytes());
        header.extend_from_slice(&size.to_le_bytes());
        header.extend_from_slice(&size.to_le_bytes());
        header.push(2);
        header.extend_from_slice(&crc32(bytes).to_le_bytes());
        header.extend_from_slice(&0_u32.to_le_bytes());
        header.extend_from_slice(&[20, 0x30]);
        header.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        header.extend_from_slice(&0x20_u32.to_le_bytes());
        header.extend_from_slice(name);
        rar_block(&mut archive, &header);
        archive.extend_from_slice(bytes);
    }
    rar_block(&mut archive, &[0x7b, 0, 0, 7, 0]);
    archive
}

fn archive(fixture: &Fixture, format: &str, members: &[(&str, &[u8])]) -> PathBuf {
    let path = fixture.root.join(format!("fixture.{format}"));
    match format {
        "zip" => write_zip(&path, members),
        "tar.gz" => {
            let encoder = flate2::write::GzEncoder::new(
                fs::File::create(&path).unwrap(),
                flate2::Compression::default(),
            );
            let mut builder = tar::Builder::new(encoder);
            for (name, bytes) in members {
                let mut header = tar::Header::new_gnu();
                header.set_size(u64::try_from(bytes.len()).unwrap());
                header.set_mode(0o644);
                header.set_cksum();
                builder.append_data(&mut header, *name, *bytes).unwrap();
            }
            builder.into_inner().unwrap().finish().unwrap();
        }
        "7z" => {
            let source = fixture.dir("sevenzip-source");
            for (name, bytes) in members {
                let member = source.join(name);
                fs::create_dir_all(member.parent().unwrap()).unwrap();
                fs::write(member, bytes).unwrap();
            }
            sevenz_rust2::compress_to_path(&source, &path).unwrap();
        }
        "rar" => fs::write(&path, stored_rar(members)).unwrap(),
        _ => panic!("unsupported test format"),
    }
    path
}

#[test]
fn stored_rar_constructor_exactly_reproduces_existing_inert_fixture() {
    assert_eq!(
        stored_rar(&[("payload.txt", b"BIO exact-path RAR regression\n")]),
        EXISTING_RAR
    );
}

#[test]
fn all_four_valid_backends_install_exact_deep_member_bytes_under_selected_root() {
    for format in ["zip", "tar.gz", "7z", "rar"] {
        let fixture = Fixture::new("backend-deep");
        let nested = (0..6)
            .map(|index| format!("nested-member-segment-{index:02}"))
            .collect::<Vec<_>>()
            .join("/");
        let deep = format!("fixture/{nested}/retained-name.txt");
        let members: &[(&str, &[u8])] = &[
            ("fixture/fixture.tp2", INERT),
            (&deep, b"deep payload exact bytes"),
        ];
        let archive = archive(&fixture, format, members);
        let prefix = (0..5)
            .map(|index| format!("selected-mods-root-segment-{index:02}"))
            .collect::<Vec<_>>()
            .join("/");
        let mods = fixture.dir(&prefix);
        let (installed, _) = extract_one_archive_global(&job(&fixture, &mods, &archive)).unwrap();
        assert_eq!(installed, mods.join("fixture"));
        assert_eq!(fs::read(installed.join("fixture.tp2")).unwrap(), INERT);
        assert_eq!(
            fs::read(installed.join(&nested).join("retained-name.txt")).unwrap(),
            b"deep payload exact bytes"
        );
        assert!(!mods.join(".bio-tmp").exists());
        fixture.finish();
    }
}

#[test]
fn zip64_member_installs_exact_tp2_bytes_under_selected_root() {
    use std::io::Write as _;

    let fixture = Fixture::new("backend-zip64");
    let archive = fixture.root.join("fixture.zip");
    let mut writer = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    writer
        .start_file(
            "fixture/fixture.tp2",
            zip::write::SimpleFileOptions::default().large_file(true),
        )
        .unwrap();
    writer.write_all(INERT).unwrap();
    writer.finish().unwrap();

    let mods = fixture.dir("selected-mods-root");
    let (installed, _) = extract_one_archive_global(&job(&fixture, &mods, &archive)).unwrap();
    assert_eq!(installed, mods.join("fixture"));
    assert_eq!(fs::read(installed.join("fixture.tp2")).unwrap(), INERT);
    assert!(!mods.join(".bio-tmp").exists());
    fixture.finish();
}

#[test]
fn existing_inert_rar_extracts_inside_owned_payload_at_deep_destination() {
    let fixture = Fixture::new("existing-rar");
    let archive = fixture.file("unchanged.rar", EXISTING_RAR);
    let mods = fixture.dir(&["long-selected-root-segment"; 6].join("/"));
    let staging = StagingJob::create(&mods, "existing inert RAR", &archive).unwrap();
    extract_archive(&archive, &archive, staging.payload()).unwrap();
    assert_eq!(
        fs::read(staging.payload().join("payload.txt")).unwrap(),
        b"BIO exact-path RAR regression\n"
    );
    assert_eq!(fs::read(archive).unwrap(), EXISTING_RAR);
    staging.finish().unwrap();
    fixture.finish();
}

#[test]
fn corrupt_backends_and_unsupported_extension_report_failure_without_installing() {
    for format in ["zip", "tar.gz", "7z", "rar", "unsupported"] {
        let fixture = Fixture::new("corrupt-backend");
        let archive = fixture.file(&format!("corrupt.{format}"), b"corrupt archive bytes");
        let mods = fixture.dir("mods");
        let error = extract_one_archive_global(&job(&fixture, &mods, &archive)).unwrap_err();
        assert_ne!(error, "");
        assert!(!mods.join("fixture").exists());
        assert!(!mods.join(".bio-tmp").exists());
        fixture.finish();
    }
}

#[test]
fn backend_member_failures_identify_operation_member_and_output_root() {
    for format in ["zip", "tar.gz", "7z", "rar"] {
        let fixture = Fixture::new("member-failure");
        let archive = archive(&fixture, format, &[("fixture/fixture.tp2", INERT)]);
        let output = fixture.dir("output");
        fixture.file("output/fixture", b"blocking ordinary file");
        let error = extract_archive(&archive, &archive, &output).unwrap_err();
        assert!(
            error.contains("fixture"),
            "member context ({format}): {error}"
        );
        assert!(
            error.contains(&output.display().to_string()),
            "output root ({format}): {error}"
        );
        assert!(
            error.contains("create")
                || error.contains("extract")
                || error.contains("write")
                || error.contains("unpack")
                || error.contains("inspect"),
            "operation ({format}): {error}"
        );
        assert_eq!(
            fs::read(output.join("fixture")).unwrap(),
            b"blocking ordinary file"
        );
        fixture.finish();
    }
}

#[test]
fn unsafe_member_paths_and_linked_ancestors_cannot_escape_payload() {
    let mut fixture = Fixture::new("unsafe-member");
    let output = fixture.dir("payload");
    let target = fixture.dir("outside");
    fixture.file("outside/keep", b"untouched");
    fixture.alias("payload/linked", &target);
    for name in ["../escape.tp2", "linked/escape.tp2"] {
        assert!(
            member_destination(&output, Path::new(name)).is_err(),
            "{name}"
        );
    }
    assert!(member_destination(&output, &target.join("escape.tp2")).is_err());
    assert!(!target.join("escape.tp2").exists());
    assert_eq!(fs::read(target.join("keep")).unwrap(), b"untouched");
    fixture.finish();
}

#[test]
fn zip_and_sevenzip_traversal_members_cannot_overwrite_external_sentinel() {
    for format in ["zip", "7z"] {
        let fixture = Fixture::new("archive-traversal");
        let output = fixture.dir("output");
        let sentinel = fixture.file("sentinel.tp2", b"unchanged");
        let archive = fixture.root.join(format!("unsafe.{format}"));
        if format == "zip" {
            write_zip(&archive, &[("../sentinel.tp2", b"overwritten")]);
        } else {
            let mut writer = sevenz_rust2::ArchiveWriter::create(&archive).unwrap();
            writer
                .push_archive_entry(
                    sevenz_rust2::ArchiveEntry::new_file("../sentinel.tp2"),
                    Some(std::io::Cursor::new(b"overwritten")),
                )
                .unwrap();
            writer.finish().unwrap();
        }
        assert!(extract_archive(&archive, &archive, &output).is_err());
        assert_eq!(fs::read(sentinel).unwrap(), b"unchanged");
        fixture.finish();
    }
}

#[test]
fn tar_gz_with_pax_global_header_extracts_its_files() {
    let fixture = Fixture::new("tar-pax-global");
    let output = fixture.dir("output");
    let archive = fixture.root.join("git-archive.tar.gz");
    let encoder = flate2::write::GzEncoder::new(
        fs::File::create(&archive).unwrap(),
        flate2::Compression::default(),
    );
    let mut builder = tar::Builder::new(encoder);
    let comment: &[u8] = b"52 comment=0123456789abcdef0123456789abcdef01234567\n";
    let mut global = tar::Header::new_ustar();
    global.set_entry_type(tar::EntryType::XGlobalHeader);
    global.set_size(u64::try_from(comment.len()).unwrap());
    global.set_mode(0o644);
    global.set_cksum();
    builder
        .append_data(&mut global, "pax_global_header", comment)
        .unwrap();
    let mut file = tar::Header::new_ustar();
    file.set_size(u64::try_from(INERT.len()).unwrap());
    file.set_mode(0o644);
    file.set_cksum();
    builder
        .append_data(&mut file, "fixture/fixture.tp2", INERT)
        .unwrap();
    builder.into_inner().unwrap().finish().unwrap();
    extract_archive(&archive, &archive, &output).unwrap();
    assert_eq!(fs::read(output.join("fixture/fixture.tp2")).unwrap(), INERT);
    assert!(!output.join("pax_global_header").exists());
    fixture.finish();
}

#[test]
fn tar_symlink_member_is_rejected_without_writing_through_target() {
    let fixture = Fixture::new("tar-symlink");
    let output = fixture.dir("output");
    let sentinel = fixture.file("outside/keep", b"unchanged");
    let archive = fixture.root.join("unsafe.tar.gz");
    let encoder = flate2::write::GzEncoder::new(
        fs::File::create(&archive).unwrap(),
        flate2::Compression::default(),
    );
    let mut builder = tar::Builder::new(encoder);
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Symlink);
    header.set_size(0);
    header.set_mode(0o777);
    header.set_cksum();
    builder
        .append_link(&mut header, "linked", "../outside")
        .unwrap();
    builder.into_inner().unwrap().finish().unwrap();
    assert!(extract_archive(&archive, &archive, &output).is_err());
    assert_eq!(fs::read(sentinel).unwrap(), b"unchanged");
    assert!(!output.join("linked").exists());
    fixture.finish();
}
