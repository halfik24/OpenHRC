use std::path::PathBuf;
use std::process::Command;

fn main() {
    slint_build::compile("ui/settings.slint").expect("slint compile failed");

    // Иконка приложения для трея: RT_ICON ресурс id=1, линкуется в exe.
    // windres есть в GNU-тулчейне; если его нет — собираемся без иконки трея.
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("icon.res");
    let rc = manifest.join("app.rc");
    let result = Command::new("windres")
        .current_dir(&manifest)
        .arg(&rc)
        .arg("-O")
        .arg("coff")
        .arg(&out)
        .status();
    match result {
        Ok(status) if status.success() => {
            println!("cargo:rustc-link-arg={}", out.display());
            println!("cargo:rerun-if-changed={}", rc.display());
            println!("cargo:rerun-if-changed={}", manifest.join("assets/app-icon.ico").display());
        }
        _ => println!("cargo:warning=windres not found: tray icon falls back to the default one"),
    }
}
