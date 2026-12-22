use std::{env, fs, path::PathBuf};

const SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // ICO stores a six-byte header, one 16-byte directory entry per size,
    // then the transparent PNGs. Keep the vector tools out of the build.
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut ico = vec![0, 0, 1, 0, SIZES.len() as u8, 0];
    let mut images = Vec::new();
    for n in SIZES {
        let asset = format!("assets/icon-{n}.png");
        println!("cargo:rerun-if-changed={asset}");
        let data = fs::read(&asset).unwrap_or_else(|err| panic!("{asset}: {err}"));
        assert!(
            data.starts_with(b"\x89PNG\r\n\x1a\n"),
            "Invalid PNG in {asset}"
        );
        assert_eq!(&data[16..20], &n.to_be_bytes(), "Wrong width in {asset}");
        assert_eq!(&data[20..24], &n.to_be_bytes(), "Wrong height in {asset}");
        assert_eq!(&data[24..26], &[8, 6], "Expected 8-bit RGBA in {asset}");
        if n == 256 {
            fs::write(dir.join("DeviceSteer.png"), &data).unwrap();
        }
        // An ICO directory encodes the 256 px edge as zero.
        ico.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((data.len() as u32).to_le_bytes());
        ico.extend(((6 + 16 * SIZES.len() + images.len()) as u32).to_le_bytes());
        images.extend(data);
    }
    ico.extend(images);
    let path = dir.join("DeviceSteer.ico");
    fs::write(&path, ico).unwrap();
    tauri_winres::WindowsResource::new()
        .set("ProductName", "DeviceSteer")
        .set("FileDescription", "DeviceSteer · Preview 28")
        .set("OriginalFilename", "devicesteer-native.exe")
        .set_icon_with_id(path.to_str().unwrap(), "101")
        .compile()
        .expect("Windows app resources");
}
