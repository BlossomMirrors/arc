use std::path::PathBuf;

fn build_locales() -> Option<PathBuf> {
    let locales = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("locales");
    println!("cargo::rerun-if-changed={}", locales.display());

    let out = PathBuf::from(std::env::var_os("OUT_DIR")?).join("locale");
    for entry in std::fs::read_dir(&locales).ok()?.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("po") {
            continue;
        }
        let Some(lang) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let dir = out.join(lang).join("LC_MESSAGES");
        if std::fs::create_dir_all(&dir).is_err() {
            continue;
        }
        let status = std::process::Command::new("msgfmt")
            .arg("-o")
            .arg(dir.join("arc-frontend.mo"))
            .arg(&path)
            .status();
        match status {
            Ok(s) if s.success() => {}

            Ok(s) => println!("cargo::warning=msgfmt failed for {}: {s}", path.display()),
            Err(e) => {
                println!("cargo::warning=msgfmt unavailable, translations skipped: {e}");
                return None;
            }
        }
    }
    Some(out)
}

fn main() {
    let locale_dir = build_locales().unwrap_or_default();
    println!("cargo::rustc-env=ARC_LOCALE_DIR={}", locale_dir.display());
}
