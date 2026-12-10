//! Gives `MoonshineLauncher.exe` its icon in Explorer and on the taskbar:
//! draws it (`src/icon.rs`) at the usual sizes and writes a compiled
//! resource file (`.res`: an icon group and its pictures) that the MSVC
//! linker takes as an input, so no resource compiler is needed. Writes
//! only into `OUT_DIR`; downloads and runs nothing.

#[path = "src/icon.rs"]
#[allow(dead_code)]
mod icon;

use std::path::PathBuf;

const SIZES: [u32; 6] = [16, 24, 32, 48, 64, 256];

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=build.rs");
    let windows_msvc = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if !windows_msvc {
        return;
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let res = out.join("launcher-icon.res");
    std::fs::write(&res, resources()).expect("write the icon resource");
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

/// The `.res` file: the empty first entry, one `RT_ICON` a size, one `RT_GROUP_ICON`.
fn resources() -> Vec<u8> {
    const RT_ICON: u16 = 3;
    const RT_GROUP_ICON: u16 = 14;
    let mut res = Vec::new();
    entry(&mut res, 0, 0, &[], 0);
    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(SIZES.len() as u16).to_le_bytes());
    for (i, &size) in SIZES.iter().enumerate() {
        let image = dib(size);
        let id = i as u16 + 1;
        let side = if size >= 256 { 0 } else { size as u8 };
        group.extend_from_slice(&[side, side, 0, 0]);
        group.extend_from_slice(&1u16.to_le_bytes());
        group.extend_from_slice(&32u16.to_le_bytes());
        group.extend_from_slice(&(image.len() as u32).to_le_bytes());
        group.extend_from_slice(&id.to_le_bytes());
        entry(&mut res, RT_ICON, id, &image, 0x1010);
    }
    entry(&mut res, RT_GROUP_ICON, 1, &group, 0x1030);
    res
}

/// One resource: its header (type and name as ordinals, US English) and data, each DWORD-aligned.
fn entry(res: &mut Vec<u8>, kind: u16, name: u16, data: &[u8], flags: u16) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    res.extend_from_slice(&0xFFFFu16.to_le_bytes());
    res.extend_from_slice(&kind.to_le_bytes());
    res.extend_from_slice(&0xFFFFu16.to_le_bytes());
    res.extend_from_slice(&name.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes()); // data version
    res.extend_from_slice(&flags.to_le_bytes());
    res.extend_from_slice(&(if kind == 0 { 0u16 } else { 0x0409u16 }).to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes()); // version
    res.extend_from_slice(&0u32.to_le_bytes()); // characteristics
    res.extend_from_slice(data);
    while !res.len().is_multiple_of(4) {
        res.push(0);
    }
}

/// An icon picture as Windows stores it: a 32-bit DIB of double height
/// (rows bottom first, BGRA), then an all-clear AND mask.
fn dib(size: u32) -> Vec<u8> {
    let rgba = icon::rgba(size);
    let mut d = Vec::new();
    d.extend_from_slice(&40u32.to_le_bytes());
    d.extend_from_slice(&(size as i32).to_le_bytes());
    d.extend_from_slice(&(2 * size as i32).to_le_bytes());
    d.extend_from_slice(&1u16.to_le_bytes());
    d.extend_from_slice(&32u16.to_le_bytes());
    d.extend_from_slice(&[0u8; 24]);
    for y in (0..size as usize).rev() {
        for x in 0..size as usize {
            let p = &rgba[(y * size as usize + x) * 4..][..4];
            d.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    let mask_row = (size as usize).div_ceil(32) * 4;
    d.extend(std::iter::repeat_n(0u8, mask_row * size as usize));
    d
}
