//! Pure-Rust LZ4 block decompressor for `.nso` segments.

pub fn decompress_block(src: &[u8], expected_len: usize) -> Result<Vec<u8>, String> {
    let mut dst = Vec::with_capacity(expected_len);
    let mut i = 0usize;

    while i < src.len() {
        let token = src[i];
        i += 1;

        let mut lit_len = (token >> 4) as usize;
        if lit_len == 15 {
            loop {
                let b = *src
                    .get(i)
                    .ok_or_else(|| "lz4: truncated literal length".to_string())?;
                i += 1;
                lit_len += b as usize;
                if b != 255 {
                    break;
                }
            }
        }

        if i + lit_len > src.len() {
            return Err("lz4: literal out of bounds".to_string());
        }
        dst.extend_from_slice(&src[i..i + lit_len]);
        i += lit_len;

        if i >= src.len() {
            break;
        }

        if i + 2 > src.len() {
            return Err("lz4: truncated match offset".to_string());
        }
        let offset = u16::from_le_bytes([src[i], src[i + 1]]) as usize;
        i += 2;
        if offset == 0 || offset > dst.len() {
            return Err(format!("lz4: invalid match offset {offset}"));
        }

        let mut match_len = ((token & 0x0F) as usize) + 4;
        if (token & 0x0F) == 15 {
            loop {
                let b = *src
                    .get(i)
                    .ok_or_else(|| "lz4: truncated match length".to_string())?;
                i += 1;
                match_len += b as usize;
                if b != 255 {
                    break;
                }
            }
        }

        for _ in 0..match_len {
            let idx = dst.len() - offset;
            let byte = dst[idx];
            dst.push(byte);
        }
    }

    if dst.len() != expected_len {
        return Err(format!(
            "lz4: decompressed {} bytes, expected {expected_len}",
            dst.len()
        ));
    }
    Ok(dst)
}
