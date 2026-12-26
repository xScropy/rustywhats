//! Gives the program its icon. The resource file is written here, byte by
//! byte, so building needs no extra tools.

#[path = "src/mark.rs"]
mod mark;

const SIDES: [u32; 6] = [16, 24, 32, 48, 64, 256];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/mark.rs");
    // An empty entry marks the file as the 32-bit kind.
    let mut file = entry(0, 0, &[]);
    let mut group = [0u16, 1, SIDES.len() as u16].map(u16::to_le_bytes).concat();
    for (index, side) in SIDES.into_iter().enumerate() {
        let picture = picture(side);
        let id = index as u16 + 1;
        // 256 is written as 0.
        group.extend([side as u8, side as u8, 0, 0, 1, 0, 32, 0]);
        group.extend((picture.len() as u32).to_le_bytes());
        group.extend(id.to_le_bytes());
        file.extend(entry(3, id, &picture));
    }
    file.extend(entry(14, 1, &group));
    let path = std::path::Path::new(&std::env::var("OUT_DIR").expect("cargo sets this")).join("rustywhats.res");
    std::fs::write(&path, file).expect("the build folder is writable");
    println!("cargo:rustc-link-arg-bins={}", path.display());
}

/// One resource with its header, padded to four bytes.
fn entry(kind: u16, id: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for number in [0xFFFF, kind, 0xFFFF, id] {
        out.extend(number.to_le_bytes());
    }
    // Version and flags; an empty entry has none.
    out.extend(0u32.to_le_bytes());
    out.extend(if data.is_empty() { [0; 4] } else { [0x30, 0x10, 0x09, 0x04] });
    out.extend([0; 8]);
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
    out
}

/// An icon's picture: a bitmap header, rows from the bottom up, and a mask.
fn picture(side: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for number in [40, side, side * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        out.extend(number.to_le_bytes());
    }
    for row in mark::pixels(side, false).chunks_exact(side as usize * 4).rev() {
        for pixel in row.as_chunks::<4>().0 {
            // Icons keep their colours unmixed with transparency.
            let alpha = pixel[3].max(1) as u32;
            out.extend([0, 1, 2].map(|part| (pixel[part] as u32 * 255 / alpha).min(255) as u8));
            out.push(pixel[3]);
        }
    }
    out.resize(out.len() + (side.div_ceil(32) * 4 * side) as usize, 0);
    out
}
