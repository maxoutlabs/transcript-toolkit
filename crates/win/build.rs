//! Gives the Windows app its icon and the version information shown in the file's Properties.
//!
//! Both are Windows resources. Instead of calling a resource compiler, this writes the compiled resource
//! file (`.res`) directly: the format is a short sequence of headers and data, documented by Microsoft
//! under "Resource file formats". Microsoft's linker takes the file as an input, so building needs no
//! extra tools and no extra crates. Other linkers do not accept `.res` files; there the app has no icon.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if !(windows && msvc) {
        return;
    }
    let ico = fs::read("assets/icon.ico").expect("assets/icon.ico is missing");
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let res = PathBuf::from(env::var("OUT_DIR").unwrap()).join("app.res");
    fs::write(&res, resources(&ico, &version)).expect("could not write app.res");
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const EN_US: u16 = 0x0409;

fn pad(b: &mut Vec<u8>) {
    while b.len() % 4 != 0 {
        b.push(0);
    }
}

/// One resource: a 32-byte header naming its type and number, then its data, padded to 4 bytes.
fn entry(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, lang: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for v in [0xFFFF, kind, 0xFFFF, id] {
        out.extend(v.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes()); // data version
    out.extend(flags.to_le_bytes());
    out.extend(lang.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // version
    out.extend(0u32.to_le_bytes()); // characteristics
    out.extend(data);
    pad(out);
}

fn resources(ico: &[u8], version: &str) -> Vec<u8> {
    let mut out = Vec::new();
    // An empty first entry marks the file as a 32-bit resource file.
    entry(&mut out, 0, 0, 0, 0, &[]);
    // An .ico file holds several images. Each becomes its own icon resource, and a group resource lists
    // them under the number the program loads, 1. The flags are the ones Microsoft's compiler uses.
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut group = vec![0, 0, 1, 0];
    group.extend((count as u16).to_le_bytes());
    for i in 0..count {
        let dir = &ico[6 + 16 * i..6 + 16 * (i + 1)];
        let size = u32::from_le_bytes(dir[8..12].try_into().unwrap()) as usize;
        let at = u32::from_le_bytes(dir[12..16].try_into().unwrap()) as usize;
        let id = i as u16 + 1;
        entry(&mut out, RT_ICON, id, 0x1010, EN_US, &ico[at..at + size]);
        group.extend(&dir[..12]);
        group.extend(id.to_le_bytes());
    }
    entry(&mut out, RT_GROUP_ICON, 1, 0x1030, EN_US, &group);
    entry(&mut out, RT_VERSION, 1, 0x0030, EN_US, &version_info(version));
    out
}

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// One block of a version resource: its length, the length and kind of its value, a name, the value, and
/// the blocks inside it, each starting on a 4-byte boundary.
fn block(key: &str, value: &[u8], text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0u8; 6];
    b.extend(utf16z(key));
    pad(&mut b);
    b.extend(value);
    for c in children {
        pad(&mut b);
        b.extend(c);
    }
    let value_len = if text { value.len() / 2 } else { value.len() };
    let len = b.len() as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b[2..4].copy_from_slice(&(value_len as u16).to_le_bytes());
    b[4..6].copy_from_slice(&u16::from(text).to_le_bytes());
    b
}

fn version_info(version: &str) -> Vec<u8> {
    let n: Vec<u32> = version.split(['.', '-', '+']).take(3).map(|x| x.parse().unwrap_or(0)).collect();
    let (major, minor, patch) = (n[0], n.get(1).copied().unwrap_or(0), n.get(2).copied().unwrap_or(0));
    let (ms, ls) = ((major << 16) | minor, patch << 16);
    // VS_FIXEDFILEINFO: signature, structure version, file and product version, flags, Windows NT, an application.
    let fixed: Vec<u8> =
        [0xFEEF_04BD, 0x0001_0000, ms, ls, ms, ls, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0].iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "Transcript Toolkit contributors"),
        ("FileDescription", "Transcript Toolkit"),
        ("FileVersion", version),
        ("InternalName", "TranscriptToolkit"),
        ("LegalCopyright", "MIT License"),
        ("OriginalFilename", "TranscriptToolkit.exe"),
        ("ProductName", "Transcript Toolkit"),
        ("ProductVersion", version),
    ]
    .iter()
    .map(|(k, v)| block(k, &utf16z(v), true, &[]))
    .collect();
    // US English, Unicode: the language and code page of the strings, as the table's name and in Translation.
    let table = block("040904B0", &[], true, &strings);
    let string_info = block("StringFileInfo", &[], true, &[table]);
    let translation = block("Translation", &[0x09, 0x04, 0xB0, 0x04], false, &[]);
    let var_info = block("VarFileInfo", &[], true, &[translation]);
    block("VS_VERSION_INFO", &fixed, false, &[string_info, var_info])
}
