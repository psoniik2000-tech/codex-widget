include!("src/icon.rs");
fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let mut ico = vec![0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 32, 0];
    for n in [4264u32, 22, 40, 32, 64, 0x200001, 0, 4096, 0, 0, 0, 0] {
        ico.extend(n.to_le_bytes());
    }
    for row in icon_pixels().chunks_exact(128).rev() {
        for px in row.chunks_exact(4) {
            ico.extend([px[2], px[1], px[0], px[3]])
        }
    }
    ico.extend([0; 128]);
    std::fs::write(out.join("widget.ico"), ico).unwrap();
    std::fs::write(
        out.join("widget.manifest"),
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
<supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
<supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}"/>
</application></compatibility></assembly>"#,
    )
    .unwrap();
    std::fs::write(
        out.join("widget.rc"),
        "1 ICON \"widget.ico\"\n1 24 \"widget.manifest\"",
    )
    .unwrap();
    let sdk = std::path::PathBuf::from(std::env::var_os("ProgramFiles(x86)").unwrap())
        .join("Windows Kits/10/bin");
    let rc = std::fs::read_dir(sdk)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("x64/rc.exe"))
        .filter(|p| p.exists())
        .max()
        .unwrap_or_else(|| "rc.exe".into());
    assert!(std::process::Command::new(rc)
        .current_dir(&out)
        .args(["/nologo", "widget.rc"])
        .status()
        .unwrap()
        .success());
    println!("cargo:rustc-link-arg={}", out.join("widget.res").display());
}
