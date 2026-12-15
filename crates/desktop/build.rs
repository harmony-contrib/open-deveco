//! Embeds `assets/icon.ico` into the executable as a Win32 icon resource on Windows MSVC,
//! so Explorer, the taskbar, and Alt+Tab show Open-DevEco's icon automatically.

use std::env;
use std::fs;
use std::path::PathBuf;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const LANG: u32 = 0x0409;

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");

    let target = env::var("TARGET").unwrap_or_default();
    if !target.contains("windows") {
        return;
    }
    if !target.contains("msvc") {
        println!("cargo:warning={target}: executable icon embedding is only configured for MSVC targets");
        return;
    }

    let ico = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon.ico");
    let Ok(bytes) = fs::read(&ico) else {
        println!(
            "cargo:warning={} is missing; run assets/make-ico.ps1 to embed the executable icon",
            ico.display()
        );
        return;
    };
    let res = resources(&bytes).unwrap_or_else(|err| panic!("{}: {err}", ico.display()));
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("icon.res");
    fs::write(&out, res).unwrap_or_else(|err| panic!("{}: {err}", out.display()));
    println!("cargo:rustc-link-arg={}", out.display());
}

fn resources(ico: &[u8]) -> Result<Vec<u8>, String> {
    if ico.len() < 6 || u16_at(ico, 2) != 1 {
        return Err("not an icon file".to_owned());
    }
    let count = usize::from(u16_at(ico, 4));
    if count == 0 || ico.len() < 6 + 16 * count {
        return Err("an icon file without any images".to_owned());
    }

    let mut res = Vec::new();
    record(&mut res, 0, 0, 0, &[]);
    for i in 0..count {
        let image = image_at(ico, i)?;
        record(&mut res, RT_ICON, (i + 1) as u16, LANG, image);
    }

    let mut group = Vec::new();
    group.extend_from_slice(&[0, 0, 1, 0]);
    group.extend_from_slice(&(count as u16).to_le_bytes());
    for i in 0..count {
        let entry = 6 + 16 * i;
        group.extend_from_slice(&ico[entry..entry + 12]);
        group.extend_from_slice(&((i + 1) as u16).to_le_bytes());
    }
    record(&mut res, RT_GROUP_ICON, 1, LANG, &group);
    Ok(res)
}

fn image_at(ico: &[u8], index: usize) -> Result<&[u8], String> {
    let entry = 6 + 16 * index;
    let len = usize::try_from(u32_at(ico, entry + 8))
        .map_err(|_| "an icon image of an impossible size".to_owned())?;
    let at = usize::try_from(u32_at(ico, entry + 12))
        .map_err(|_| "an icon image outside the file".to_owned())?;
    ico.get(at..at + len)
        .ok_or_else(|| "a truncated icon image".to_owned())
}

fn record(res: &mut Vec<u8>, kind: u16, id: u16, lang: u32, data: &[u8]) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    res.extend_from_slice(&[0xff, 0xff]);
    res.extend_from_slice(&kind.to_le_bytes());
    res.extend_from_slice(&[0xff, 0xff]);
    res.extend_from_slice(&id.to_le_bytes());
    res.extend_from_slice(&lang.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes());
    res.extend_from_slice(data);
    while !res.len().is_multiple_of(4) {
        res.push(0);
    }
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}
