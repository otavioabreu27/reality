//! Minimal deterministic `.tar.xz` writer for installer test fixtures.
//!
//! The archive is written with the standard tar format and an uncompressed
//! (stored) LZMA2 stream inside an XZ container so tests do not shell out to
//! host `tar`/`xz` binaries to build fixtures.

pub fn tar_xz_binary(path: &str, content: &[u8]) -> Vec<u8> {
    tar_xz_binary_with_mode(path, content, 0o755)
}

/// Build a deterministic `.tar.xz` archive with an explicit file mode.
pub fn tar_xz_binary_with_mode(path: &str, content: &[u8], mode: u32) -> Vec<u8> {
    xz_stored(&tar_single_file(path, content, mode))
}

fn tar_single_file(name: &str, content: &[u8], mode: u32) -> Vec<u8> {
    assert!(
        name.len() <= 100,
        "fixture tar entry name is too long: {name}"
    );
    let mut header = [0u8; 512];
    header[..name.len()].copy_from_slice(name.as_bytes());
    write_octal(&mut header[100..108], mode as u64);
    write_octal(&mut header[108..116], 0);
    write_octal(&mut header[116..124], 0);
    write_octal(&mut header[124..136], content.len() as u64);
    write_octal(&mut header[136..148], 0);
    header[148..156].fill(b' ');
    header[156] = b'0';
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    let checksum: u32 = header.iter().map(|&byte| byte as u32).sum();
    let checksum_text = format!("{checksum:06o}\0 ");
    header[148..156].copy_from_slice(checksum_text.as_bytes());

    let mut tar = Vec::new();
    tar.extend_from_slice(&header);
    tar.extend_from_slice(content);
    let padding = (512 - (content.len() % 512)) % 512;
    tar.resize(tar.len() + padding, 0);
    tar.extend_from_slice(&[0u8; 1024]);
    tar
}

fn write_octal(field: &mut [u8], value: u64) {
    let width = field.len();
    let text = format!("{value:0width$o}", width = width - 1);
    let bytes = text.as_bytes();
    assert!(bytes.len() < width, "octal field overflow");
    field.fill(b'0');
    field[width - 1 - bytes.len()..width - 1].copy_from_slice(bytes);
    field[width - 1] = 0;
}

fn xz_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\xFD7zXZ\x00");
    let stream_flags = [0u8, 0u8];
    out.extend_from_slice(&stream_flags);
    out.extend_from_slice(&crc32(&stream_flags).to_le_bytes());

    let compressed = lzma2_uncompressed(data);
    // Block Flags (one filter, no size fields), LZMA2 id, one-byte property, 4 KiB dictionary.
    let header_body = [0x00_u8, 0x21, 0x01, 0x00];

    let raw_header_len = 1 + header_body.len() + 4;
    let header_len = (raw_header_len + 3) & !3;
    let mut block_header = Vec::with_capacity(header_len);
    block_header.push((header_len / 4 - 1) as u8);
    block_header.extend_from_slice(&header_body);
    block_header.resize(header_len - 4, 0);
    let header_crc = crc32(&block_header);
    block_header.extend_from_slice(&header_crc.to_le_bytes());
    assert_eq!(block_header.len(), header_len);

    let unpadded_block_size = block_header.len() + compressed.len();
    out.extend_from_slice(&block_header);
    out.extend_from_slice(&compressed);
    let block_padding = (4 - (compressed.len() % 4)) % 4;
    out.resize(out.len() + block_padding, 0);

    let mut index = Vec::new();
    index.push(0x00); // Index indicator.
    index.extend_from_slice(&vli(1));
    index.extend_from_slice(&vli(unpadded_block_size as u64));
    index.extend_from_slice(&vli(data.len() as u64));
    let index_padding = (4 - (index.len() % 4)) % 4;
    index.resize(index.len() + index_padding, 0);
    let index_crc = crc32(&index);
    index.extend_from_slice(&index_crc.to_le_bytes());
    assert_eq!(index.len() % 4, 0);
    out.extend_from_slice(&index);

    let backward_size = (index.len() / 4 - 1) as u32;
    let mut footer_crc_input = Vec::new();
    footer_crc_input.extend_from_slice(&backward_size.to_le_bytes());
    footer_crc_input.extend_from_slice(&stream_flags);
    out.extend_from_slice(&crc32(&footer_crc_input).to_le_bytes());
    out.extend_from_slice(&backward_size.to_le_bytes());
    out.extend_from_slice(&stream_flags);
    out.extend_from_slice(b"YZ");
    out
}

fn lzma2_uncompressed(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (index, chunk) in data.chunks(65_536).enumerate() {
        // First chunk resets the dictionary; subsequent chunks continue it.
        out.push(if index == 0 { 0x01 } else { 0x02 });
        let size_minus_one = chunk.len() - 1;
        out.push((size_minus_one >> 8) as u8);
        out.push(size_minus_one as u8);
        out.extend_from_slice(chunk);
    }
    out.push(0x00); // End of LZMA2 stream.
    out
}

fn vli(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 0x80 {
        out.push(((value as u8) & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xedb8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}
