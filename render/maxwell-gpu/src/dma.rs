//! Maxwell DMA (`0xB0B5`) linear <-> Tegra X1 block-linear swizzle and Fermi 2D (`0x902D`) blit.

/// Tegra X1 GOB (Group of Bytes) width in bytes (64 bytes) and height in rows (8 rows).
pub const GOB_WIDTH: usize = 64;
pub const GOB_HEIGHT: usize = 8;
pub const GOB_SIZE: usize = GOB_WIDTH * GOB_HEIGHT; // 512 bytes

/// Computes the byte offset within a Tegra X1 block-linear surface for `(x_bytes, y)`
/// given `width_bytes` and `block_height_gobs` (power of 2, typically 1..=16).
#[inline]
pub fn block_linear_offset(
    x_bytes: usize,
    y: usize,
    width_bytes: usize,
    block_height_gobs: usize,
) -> usize {
    let block_height_gobs = block_height_gobs.max(1);
    let gob_width_in_gobs = width_bytes.div_ceil(GOB_WIDTH).max(1);

    let x_gob = x_bytes / GOB_WIDTH;
    let y_gob = y / GOB_HEIGHT;
    let block_y = y_gob / block_height_gobs;
    let gob_in_block_y = y_gob % block_height_gobs;

    let gob_index = (block_y * gob_width_in_gobs + x_gob) * block_height_gobs + gob_in_block_y;
    let x_in_gob = x_bytes % GOB_WIDTH;
    let y_in_gob = y % GOB_HEIGHT;

    // Tegra X1 GOB internal swizzle:
    // offset = ((x & 0x3F) >> 5) << 8 | ((y & 0x7) >> 1) << 6 | ((x & 0x1F) >> 4) << 5 | (y & 1) << 4 | (x & 0xF)
    let intra_gob = ((x_in_gob & 0x20) << 3)
        | ((y_in_gob & 0x06) << 5)
        | ((x_in_gob & 0x10) << 1)
        | ((y_in_gob & 0x01) << 4)
        | (x_in_gob & 0x0F);

    gob_index * GOB_SIZE + intra_gob
}

/// Converts a pitch-linear image buffer into Tegra X1 block-linear layout.
pub fn linear_to_block_linear(
    src: &[u8],
    width_bytes: usize,
    height: usize,
    block_height_gobs: usize,
) -> Vec<u8> {
    let bh_gobs = block_height_gobs.max(1);
    let gob_w = width_bytes.div_ceil(GOB_WIDTH).max(1);
    let gob_h = height.div_ceil(GOB_HEIGHT).div_ceil(bh_gobs) * bh_gobs;
    let mut dst = vec![0u8; gob_w * gob_h * GOB_SIZE];
    let dst_len = dst.len();

    for y in 0..height {
        let row_start = y * width_bytes;
        if row_start >= src.len() {
            break;
        }
        let y_gob = y / GOB_HEIGHT;
        let y_in_gob = y % GOB_HEIGHT;
        let block_y = y_gob / bh_gobs;
        let gob_in_block_y = y_gob % bh_gobs;
        let gob_row_base = block_y * gob_w * bh_gobs + gob_in_block_y;
        let y_intra = ((y_in_gob & 0x06) << 5) | ((y_in_gob & 0x01) << 4);

        let mut x = 0;
        while x < width_bytes {
            let x_gob = x / GOB_WIDTH;
            let x_in_gob = x % GOB_WIDTH;
            let gob_base = (gob_row_base + x_gob * bh_gobs) * GOB_SIZE;
            // Disjoint intra-GOB bits guarantee bytes x..x+16 are contiguous when x & 0xF == 0.
            let seg_off = gob_base
                + (((x_in_gob & 0x20) << 3)
                    | y_intra
                    | ((x_in_gob & 0x10) << 1)
                    | (x_in_gob & 0x0F));

            if (x & 0x0F) == 0
                && x + 16 <= width_bytes
                && row_start + x + 16 <= src.len()
                && seg_off + 16 <= dst_len
            {
                dst[seg_off..seg_off + 16].copy_from_slice(&src[row_start + x..row_start + x + 16]);
                x += 16;
            } else {
                if let Some(&b) = src.get(row_start + x) {
                    if seg_off < dst_len {
                        dst[seg_off] = b;
                    }
                }
                x += 1;
            }
        }
    }
    dst
}

/// Converts a Tegra X1 block-linear buffer back into pitch-linear layout.
pub fn block_linear_to_linear(
    src: &[u8],
    width_bytes: usize,
    height: usize,
    block_height_gobs: usize,
) -> Vec<u8> {
    let bh_gobs = block_height_gobs.max(1);
    let gob_w = width_bytes.div_ceil(GOB_WIDTH).max(1);
    let mut dst = vec![0u8; width_bytes * height];

    for y in 0..height {
        let row_start = y * width_bytes;
        let y_gob = y / GOB_HEIGHT;
        let y_in_gob = y % GOB_HEIGHT;
        let block_y = y_gob / bh_gobs;
        let gob_in_block_y = y_gob % bh_gobs;
        let gob_row_base = block_y * gob_w * bh_gobs + gob_in_block_y;
        let y_intra = ((y_in_gob & 0x06) << 5) | ((y_in_gob & 0x01) << 4);

        let mut x = 0;
        while x < width_bytes {
            let x_gob = x / GOB_WIDTH;
            let x_in_gob = x % GOB_WIDTH;
            let gob_base = (gob_row_base + x_gob * bh_gobs) * GOB_SIZE;
            // Disjoint intra-GOB bits guarantee bytes x..x+16 are contiguous when x & 0xF == 0.
            let seg_off = gob_base
                + (((x_in_gob & 0x20) << 3)
                    | y_intra
                    | ((x_in_gob & 0x10) << 1)
                    | (x_in_gob & 0x0F));

            if (x & 0x0F) == 0 && x + 16 <= width_bytes && seg_off + 16 <= src.len() {
                dst[row_start + x..row_start + x + 16].copy_from_slice(&src[seg_off..seg_off + 16]);
                x += 16;
            } else {
                if let Some(&b) = src.get(seg_off) {
                    dst[row_start + x] = b;
                }
                x += 1;
            }
        }
    }
    dst
}
