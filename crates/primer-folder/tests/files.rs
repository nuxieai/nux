//! What a folder's files are: whether the folder is an Experience written
//! in Nux, and what kind each other file is.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::AssetKind;
use primer_folder::{SYMBOL_FILES_SHA256, asset_kind, asset_kind_from_offset, files_sha256, is_nux_folder, kept_at, reads_header, video_tail_offset};

/// A folder is written in Nux when `main.pr` is at its top, beside
/// whatever else it holds; a `main.pr` in a folder under it, a test file
/// or another file named like it is not the root's file. Oracle: the
/// ruling that an Experience is Nux when its folder has `main.pr`.
#[test]
fn a_folder_is_nux_when_main_nux_is_at_its_top() {
    assert!(is_nux_folder(["main.pr"]));
    assert!(is_nux_folder(["assets/mark.png", "paywall.pr", "main.pr", "main.test.pr"]));
    assert!(!is_nux_folder(["parts/main.pr", "paywall.pr"]));
    assert!(!is_nux_folder(["main.test.pr"]));
    assert!(!is_nux_folder(["main.pr.bak", "main", "experience.json"]));
    assert!(!is_nux_folder([]));
}

/// The digest of a set's files is SHA-256 over each file's path, a NUL,
/// its length, a NUL and its text, and a host keeps each file under the
/// folder the pinned digest names. Oracle: SHA-256 of the same bytes,
/// worked out apart from the crate (Python's `hashlib`), and of nothing.
#[test]
fn files_are_kept_under_their_digest() {
    let files = [("a.tsv".to_string(), "x".to_string()), ("b/c.tsv".to_string(), "yz".to_string())];
    assert_eq!(files_sha256(&files), "b5a09996456b1e1e8fcc75639ed98b69c6c5f9a3da1c4d895bf65eb0d985e3df");
    assert_eq!(files_sha256(&[]), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(kept_at("lucide/x.tsv"), format!("nux-symbols/{SYMBOL_FILES_SHA256}/lucide/x.tsv"));
}

/// A PNG's signature and header chunk, `IHDR`, of `width` by `height`.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(13u32.to_be_bytes());
    bytes.extend(b"IHDR");
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    // Depth 8, color and alpha, then the default methods.
    bytes.extend([8, 6, 0, 0, 0]);
    bytes
}

/// A JPEG's start, an `APP0` segment of `app` bytes after its length, then
/// a baseline frame header of `width` by `height`.
fn jpeg(app: u16, width: u16, height: u16) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xd8, 0xff, 0xe0];
    bytes.extend((app + 2).to_be_bytes());
    bytes.extend(vec![0u8; usize::from(app)]);
    bytes.extend([0xff, 0xc0, 0x00, 0x11, 0x08]);
    bytes.extend(height.to_be_bytes());
    bytes.extend(width.to_be_bytes());
    bytes.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    bytes
}

/// A WebP's container around its first chunk, `kind`, holding `chunk`.
fn webp(kind: &[u8; 4], chunk: &[u8]) -> Vec<u8> {
    let mut bytes = b"RIFF".to_vec();
    bytes.extend(u32::try_from(4 + 8 + chunk.len()).unwrap().to_le_bytes());
    bytes.extend(b"WEBP");
    bytes.extend(kind);
    bytes.extend(u32::try_from(chunk.len()).unwrap().to_le_bytes());
    bytes.extend(chunk);
    bytes
}

/// An extended WebP (`VP8X`): its flags, then the canvas's width and
/// height less one, each in three bytes.
fn webp_extended(width: u32, height: u32) -> Vec<u8> {
    let mut chunk = vec![0, 0, 0, 0];
    chunk.extend(&(width - 1).to_le_bytes()[..3]);
    chunk.extend(&(height - 1).to_le_bytes()[..3]);
    webp(b"VP8X", &chunk)
}

/// A lossy WebP (`VP8 `): a key frame's tag, its start code, then its
/// width and height in fourteen bits each, no scaling.
fn webp_lossy(width: u16, height: u16) -> Vec<u8> {
    let mut chunk = vec![0x30, 0x01, 0x00, 0x9d, 0x01, 0x2a];
    chunk.extend(width.to_le_bytes());
    chunk.extend(height.to_le_bytes());
    webp(b"VP8 ", &chunk)
}

/// A lossless WebP (`VP8L`): its signature, then the width and height
/// less one in fourteen bits each, packed from the lowest bit.
fn webp_lossless(width: u32, height: u32) -> Vec<u8> {
    let bits = (width - 1) | ((height - 1) << 14);
    let mut chunk = vec![0x2f];
    chunk.extend(bits.to_le_bytes());
    webp(b"VP8L", &chunk)
}

/// A picture's size is read from its header, by the kind its first bytes
/// say, whatever its name's ending and however it is cased. Oracle: the
/// published layouts of a PNG's `IHDR`, a JPEG's frame header after the
/// segments before it, and a WebP's three kinds of first chunk.
#[test]
fn a_picture_s_size_is_read_from_its_header() {
    let picture = AssetKind::Picture { width: 80, height: 40 };
    for (path, header) in [
        ("assets/mark.png", png(80, 40)),
        ("assets/mark.PNG", png(80, 40)),
        ("assets/mark.jpg", jpeg(0, 80, 40)),
        ("assets/mark.jpeg", jpeg(14, 80, 40)),
        ("assets/mark.webp", webp_extended(80, 40)),
        ("assets/mark.webp", webp_lossy(80, 40)),
        ("assets/mark.webp", webp_lossless(80, 40)),
        // Told apart by their bytes, not their names.
        ("assets/mark.jpg", png(80, 40)),
    ] {
        assert!(reads_header(path), "{path}");
        assert_eq!(asset_kind(path, &header), picture, "{path}: {header:?}");
    }
}

/// A file named as a picture whose bytes give no size, or a size of 0, is
/// another kind of file, as the phone's import would not take it; a
/// font is a font by its name, and any other file is another kind, its
/// bytes unread.
#[test]
fn a_file_is_a_font_or_another_kind_by_its_name() {
    for (path, header) in [
        ("assets/mark.png", b"no picture's first bytes".to_vec()),
        ("assets/mark.png", Vec::new()),
        ("assets/mark.png", png(0, 40)),
        ("assets/mark.webp", webp_extended(80, 40)[..20].to_vec()),
        ("assets/mark.jpg", vec![0xff, 0xd8, 0xff, 0xda, 0x00, 0x02]),
    ] {
        assert_eq!(asset_kind(path, &header), AssetKind::Other, "{path}: {header:?}");
    }
    for path in ["assets/brand.ttf", "assets/brand-bold.OTF"] {
        assert!(!reads_header(path), "{path}");
        assert_eq!(asset_kind(path, &[]), AssetKind::Font, "{path}");
    }
    for path in ["notes.txt", "assets/mark", "assets/mark.png.txt", "assets/mark.gif"] {
        assert!(!reads_header(path), "{path}");
        assert_eq!(asset_kind(path, &png(80, 40)), AssetKind::Other, "{path}");
    }
}

fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend(u32::try_from(8 + body.len()).unwrap().to_be_bytes());
    out.extend(kind);
    out.extend(body);
    out
}

fn mp4_tkhd(version: u8, width: u32, height: u32, rotated: bool) -> Vec<u8> {
    let (matrix_at, size_at, len) = if version == 1 { (52, 88, 96) } else { (40, 76, 84) };
    let mut body = vec![0u8; len];
    body[0] = version;
    if rotated {
        body[matrix_at + 4..matrix_at + 8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        body[matrix_at + 12..matrix_at + 16].copy_from_slice(&0xffff_0000u32.to_be_bytes());
    } else {
        body[matrix_at..matrix_at + 4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        body[matrix_at + 16..matrix_at + 20].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    }
    body[matrix_at + 32..matrix_at + 36].copy_from_slice(&0x4000_0000u32.to_be_bytes());
    body[size_at..size_at + 4].copy_from_slice(&(width << 16).to_be_bytes());
    body[size_at + 4..size_at + 8].copy_from_slice(&(height << 16).to_be_bytes());
    mp4_box(b"tkhd", &body)
}

fn mp4_hdlr(handler: &[u8; 4]) -> Vec<u8> {
    let mut body = vec![0u8; 12];
    body[8..12].copy_from_slice(handler);
    mp4_box(b"mdia", &mp4_box(b"hdlr", &body))
}

fn mp4(version: u8, width: u32, height: u32, rotated: bool, audio_first: bool) -> Vec<u8> {
    let ftyp = mp4_box(b"ftyp", b"isom\x00\x00\x02\x00isom");
    let mut moov_body = Vec::new();
    if audio_first {
        let mut audio_trak = mp4_tkhd(0, 100, 100, false);
        audio_trak.extend(mp4_hdlr(b"soun"));
        moov_body.extend(mp4_box(b"trak", &audio_trak));
    }
    let mut video_trak = mp4_tkhd(version, width, height, rotated);
    video_trak.extend(mp4_hdlr(b"vide"));
    moov_body.extend(mp4_box(b"trak", &video_trak));
    let mut bytes = ftyp;
    bytes.extend(mp4_box(b"moov", &moov_body));
    bytes
}

fn ebml(id: &[u8], body: &[u8]) -> Vec<u8> {
    assert!(body.len() < 127);
    let mut out = id.to_vec();
    out.push(0x80 | (body.len() as u8));
    out.extend(body);
    out
}

fn webm(width: u32, height: u32, unknown_segment_size: bool) -> Vec<u8> {
    let mut video = ebml(&[0xb0], &width.to_be_bytes());
    video.extend(ebml(&[0xba], &height.to_be_bytes()));
    let track = ebml(&[0xae], &ebml(&[0xe0], &video));
    let tracks = ebml(&[0x16, 0x54, 0xae, 0x6b], &track);
    let mut bytes = ebml(&[0x1a, 0x45, 0xdf, 0xa3], &[]);
    if unknown_segment_size {
        bytes.extend([0x18, 0x53, 0x80, 0x67, 0xff]);
        bytes.extend(tracks);
    } else {
        bytes.extend(ebml(&[0x18, 0x53, 0x80, 0x67], &tracks));
    }
    bytes
}

/// A video's size is read from its header (ISO BMFF MP4/MOV or WebM EBML),
/// including version-1 track headers, 90-degree rotation matrices, audio
/// tracks before the video track, and unknown-size WebM segments.
#[test]
fn a_video_s_size_is_read_from_its_header() {
    let video = AssetKind::Video { width: 1280, height: 720 };
    for (path, header) in [
        ("assets/intro.mp4", mp4(0, 1280, 720, false, false)),
        ("assets/intro.MP4", mp4(1, 1280, 720, false, true)),
        ("assets/intro.mov", mp4(0, 720, 1280, true, false)),
        ("assets/intro.webm", webm(1280, 720, false)),
        ("assets/intro.WEBM", webm(1280, 720, true)),
    ] {
        assert!(reads_header(path), "{path}");
        assert_eq!(asset_kind(path, &header), video, "{path}");
    }
    // Corrupt, empty, or zero-dimension headers are treated as Other.
    for (path, header) in [
        ("assets/intro.mp4", Vec::new()),
        ("assets/intro.mp4", b"not a video".to_vec()),
        ("assets/intro.mp4", mp4(0, 0, 720, false, false)),
        ("assets/intro.webm", webm(0, 720, false)),
        ("assets/intro.mov", png(80, 40)),
    ] {
        assert_eq!(asset_kind(path, &header), AssetKind::Other, "{path}");
    }
    // Non-faststart MP4 whose `moov` sits past the read prefix reports the
    // exact byte offset of `moov` and parses cleanly from that slice.
    let ftyp = mp4_box(b"ftyp", b"isom\x00\x00\x02\x00isom");
    let mdat_payload = vec![0u8; 64];
    let mdat = mp4_box(b"mdat", &mdat_payload);
    let mut moov_body = Vec::new();
    let mut video_trak = mp4_tkhd(0, 1920, 1080, false);
    video_trak.extend(mp4_hdlr(b"vide"));
    moov_body.extend(mp4_box(b"trak", &video_trak));
    let moov = mp4_box(b"moov", &moov_body);
    let mut full = Vec::new();
    full.extend(&ftyp);
    full.extend(&mdat);
    let moov_at = full.len();
    full.extend(&moov);
    let prefix = &full[..ftyp.len() + 16];
    assert_eq!(asset_kind("assets/late.mp4", prefix), AssetKind::Other);
    let offset = video_tail_offset("assets/late.mp4", prefix).expect("tail offset");
    assert_eq!(offset, u64::try_from(moov_at).unwrap());
    assert_eq!(asset_kind_from_offset("assets/late.mp4", &full[moov_at..]), AssetKind::Video { width: 1920, height: 1080 });

    // `moov` starting at the exact end of the read prefix returns that boundary offset.
    let exact_boundary = &full[..moov_at];
    assert_eq!(asset_kind("assets/late.mp4", exact_boundary), AssetKind::Other);
    let offset = video_tail_offset("assets/late.mp4", exact_boundary).expect("exact boundary moov offset");
    assert_eq!(offset, u64::try_from(moov_at).unwrap());
    assert_eq!(asset_kind_from_offset("assets/late.mp4", &full[moov_at..]), AssetKind::Video { width: 1920, height: 1080 });

    // `moov` straddling the prefix boundary returns `moov`'s start offset, not EOF.
    let straddling_moov = &full[..moov_at + 20];
    assert_eq!(asset_kind("assets/late.mp4", straddling_moov), AssetKind::Other);
    let offset = video_tail_offset("assets/late.mp4", straddling_moov).expect("straddling moov offset");
    assert_eq!(offset, u64::try_from(moov_at).unwrap());
    assert_eq!(asset_kind_from_offset("assets/late.mp4", &full[moov_at..]), AssetKind::Video { width: 1920, height: 1080 });

    // `moov`'s 8-byte header straddling the prefix boundary returns `moov`'s start offset.
    let straddling_header = &full[..moov_at + 4];
    assert_eq!(asset_kind("assets/late.mp4", straddling_header), AssetKind::Other);
    let offset = video_tail_offset("assets/late.mp4", straddling_header).expect("straddling header offset");
    assert_eq!(offset, u64::try_from(moov_at).unwrap());
    assert_eq!(asset_kind_from_offset("assets/late.mp4", &full[moov_at..]), AssetKind::Video { width: 1920, height: 1080 });

    // `moov` with size == 0 (runs to EOF) truncated by the read prefix returns `moov`'s start offset.
    let mut eof_moov = Vec::new();
    eof_moov.extend(&ftyp);
    eof_moov.extend(&mdat);
    let eof_moov_at = eof_moov.len();
    eof_moov.extend(0u32.to_be_bytes());
    eof_moov.extend(b"moov");
    eof_moov.extend(&moov_body);
    let straddling_eof_moov = &eof_moov[..eof_moov_at + 20];
    assert_eq!(asset_kind("assets/eof.mp4", straddling_eof_moov), AssetKind::Other);
    let offset = video_tail_offset("assets/eof.mp4", straddling_eof_moov).expect("eof moov offset");
    assert_eq!(offset, u64::try_from(eof_moov_at).unwrap());
    assert_eq!(asset_kind_from_offset("assets/eof.mp4", &eof_moov[eof_moov_at..]), AssetKind::Video { width: 1920, height: 1080 });
}

#[test]
fn audio_assets_are_detected_by_extension_and_header_magic() {
    for (path, valid_header) in [
        ("sfx/hit.wav", b"RIFF\x24\x00\x00\x00WAVEfmt ".as_slice()),
        ("sfx/bgm.mp3", b"ID3\x03\x00\x00\x00\x00\x00\x00".as_slice()),
        ("sfx/sync_m1_nocrc.mp3", &[0xFF, 0xFB, 0x90, 0x00]),
        ("sfx/sync_m1_crc.mp3", &[0xFF, 0xFA, 0x90, 0x00]),
        ("sfx/sync_m2_nocrc.mp3", &[0xFF, 0xF3, 0x48, 0x00]),
        ("sfx/sync_m2_crc.mp3", &[0xFF, 0xF2, 0x48, 0x00]),
        ("sfx/sync_m25_nocrc.mp3", &[0xFF, 0xE3, 0x48, 0x00]),
        ("sfx/sync_m25_crc.mp3", &[0xFF, 0xE2, 0x48, 0x00]),
        ("sfx/loop.ogg", b"OggS\x00\x02".as_slice()),
        ("sfx/voice.m4a", b"\x00\x00\x00\x18ftypM4A ".as_slice()),
        ("sfx/ping.aac", &[0xFF, 0xF1, 0x50, 0x80]),
        ("sfx/hi.flac", b"fLaC\x00\x00\x00\x22".as_slice()),
    ] {
        assert!(primer_folder::reads_header(path), "{path} must read header");
        assert_eq!(asset_kind(path, valid_header), AssetKind::Audio, "{path}");
        assert_eq!(asset_kind(path, b"not valid audio bytes"), AssetKind::Other, "{path} rejects bad header");
    }
    // Raw MP3 header validation must reject non-Layer-III headers (ADTS AAC, reserved version,
    // invalid bitrate/sample-rate, and 0xFF garbage).
    for invalid_mp3 in [
        [0xFFu8, 0xFF, 0x00, 0x00].as_slice(),
        [0xFFu8, 0xF1, 0x50, 0x80].as_slice(),
        [0xFFu8, 0xEA, 0x90, 0x00].as_slice(),
        [0xFFu8, 0xFB, 0xF0, 0x00].as_slice(),
        [0xFFu8, 0xFB, 0x9C, 0x00].as_slice(),
    ] {
        assert_eq!(
            asset_kind("sfx/bad.mp3", invalid_mp3),
            AssetKind::Other,
            "invalid mp3 sync bytes {invalid_mp3:02X?} must be rejected"
        );
    }
}

#[test]
fn media_asset_path_and_video_poster_hash_handle_video_types() {
    let hash = "a".repeat(64);
    assert_eq!(primer_folder::media_asset_path(&hash, "image/png"), format!(".nuxie/media/{hash}.png"));
    assert_eq!(primer_folder::media_asset_path(&hash, "image/jpeg"), format!(".nuxie/media/{hash}.jpg"));
    assert_eq!(primer_folder::media_asset_path(&hash, "image/webp"), format!(".nuxie/media/{hash}.webp"));
    assert_eq!(primer_folder::media_asset_path(&hash, "video/mp4"), format!(".nuxie/media/{hash}.mp4"));
    assert_eq!(primer_folder::media_asset_path(&hash, "video/quicktime"), format!(".nuxie/media/{hash}.mov"));
    assert_eq!(primer_folder::media_asset_path(&hash, "video/webm"), format!(".nuxie/media/{hash}.webm"));
    assert_eq!(primer_folder::media_asset_path(&hash, "model/gltf-binary"), format!(".nuxie/media/{hash}.glb"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/mpeg"), format!(".nuxie/media/{hash}.mp3"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/mpeg; charset=binary"), format!(".nuxie/media/{hash}.mp3"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/mp3"), format!(".nuxie/media/{hash}.mp3"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/mp4"), format!(".nuxie/media/{hash}.m4a"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/x-m4a"), format!(".nuxie/media/{hash}.m4a"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/m4a"), format!(".nuxie/media/{hash}.m4a"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/aac"), format!(".nuxie/media/{hash}.aac"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/wav"), format!(".nuxie/media/{hash}.wav"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/x-wav"), format!(".nuxie/media/{hash}.wav"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/wave"), format!(".nuxie/media/{hash}.wav"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/flac"), format!(".nuxie/media/{hash}.flac"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/x-flac"), format!(".nuxie/media/{hash}.flac"));
    assert_eq!(primer_folder::media_asset_path(&hash, "audio/ogg"), format!(".nuxie/media/{hash}.ogg"));

    let mp3_path = primer_folder::media_asset_path(&hash, "audio/mpeg");
    assert_eq!(primer_folder::media_asset_hash(&mp3_path), Some(hash.as_str()));

    let glb_path = primer_folder::media_asset_path(&hash, "model/gltf-binary");
    assert_eq!(primer_folder::media_asset_hash(&glb_path), Some(hash.as_str()));

    let mp4_path = primer_folder::media_asset_path(&hash, "video/mp4");
    assert_eq!(primer_folder::media_asset_hash(&mp4_path), Some(hash.as_str()));
    let poster_path = format!("{mp4_path}.poster.jpg");
    assert_eq!(primer_folder::media_asset_hash(&poster_path), None);
    assert_eq!(primer_folder::media_video_poster_hash(&poster_path), Some(hash.as_str()));
    assert_eq!(primer_folder::media_video_poster_hash(&format!(".nuxie/media/{hash}.png.poster.jpg")), None);
}
