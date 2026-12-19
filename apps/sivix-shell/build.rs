//! Embeds the DPI-aware manifest and bakes in the SHA-256 of the mirage.exe that ships
//! with this build (dist/mirage.sha256, written by `xtask`/the release workflow).

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/mirage.sha256");
    println!("cargo:rerun-if-changed={}", root.display());
    println!("cargo:rerun-if-env-changed=ADWIN_MIRAGE_SHA256");
    if std::env::var("ADWIN_MIRAGE_SHA256").is_err() {
        if let Ok(h) = std::fs::read_to_string(&root) {
            let h = h.trim();
            if h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()) {
                println!("cargo:rustc-env=ADWIN_MIRAGE_SHA256={h}");
            } else {
                println!("cargo:warning=dist/mirage.sha256 is not a SHA-256 hex digest; Mirage won't be launched");
            }
        } else {
            println!("cargo:warning=no dist/mirage.sha256; this build won't launch Mirage");
        }
    }

    // The pinned Mirage itself rides inside SivixOS.exe when dist/mirage.exe is present
    // (setup unpacks it, so a single file is all anyone has to download).
    let mirage_exe = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/mirage.exe");
    println!("cargo:rerun-if-changed={}", mirage_exe.display());
    println!("cargo:rustc-check-cfg=cfg(sivix_embed_mirage)");
    if mirage_exe.exists() {
        println!("cargo:rustc-cfg=sivix_embed_mirage");
    } else {
        println!("cargo:warning=no dist/mirage.exe; Mirage won't be bundled in this build");
    }

    // Sivix Files (apps/sivix-files) rides along the same way.
    let files_exe = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/SivixFiles.exe");
    println!("cargo:rerun-if-changed={}", files_exe.display());
    println!("cargo:rustc-check-cfg=cfg(sivix_embed_files)");
    if files_exe.exists() {
        println!("cargo:rustc-cfg=sivix_embed_files");
    } else {
        println!("cargo:warning=no dist/SivixFiles.exe; Sivix Files won't be bundled in this build");
    }

    // Sivix Settings (apps/sivix-settings) too.
    let settings_exe = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/SivixSettings.exe");
    println!("cargo:rerun-if-changed={}", settings_exe.display());
    println!("cargo:rustc-check-cfg=cfg(sivix_embed_settings)");
    if settings_exe.exists() {
        println!("cargo:rustc-cfg=sivix_embed_settings");
    } else {
        println!("cargo:warning=no dist/SivixSettings.exe; Sivix Settings won't be bundled in this build");
    }

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
    }
    let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/sivixos.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon.to_str().unwrap_or_default())
        .set("ProductName", "Sivix OS")
        .set("CompanyName", "Sivix")
        .set("OriginalFilename", "SivixOS.exe")
        .set("FileDescription", "Sivix OS shell — GNOME-style top bar, Quick Settings and Dash")
        .set_manifest(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
        processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>"#,
        );
    if let Err(e) = res.compile() {
        println!("cargo:warning=could not embed the manifest: {e}");
    }
}
