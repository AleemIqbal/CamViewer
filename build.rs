// The Windows icon and version details. Without the resource tool the program still builds, only plainer.
fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-env-changed=CAMVIEWER_CLANG");
    google_client();
    let (Ok(_), Ok(clang)) = (std::env::var("CARGO_CFG_WINDOWS"), std::env::var("CAMVIEWER_CLANG")) else { return };
    let out = format!("{}/app.o", std::env::var("OUT_DIR").unwrap());
    let tool = std::path::Path::new(&clang).with_file_name("llvm-windres.exe");
    let done = std::process::Command::new(tool).args(["--no-preprocess", "-F", "pe-x86-64", "assets/app.rc", &out]).status();
    if done.is_ok_and(|s| s.success()) { println!("cargo:rustc-link-arg-bins={out}") } else { println!("cargo:warning=no icon") }
}

/// Google sign-in for Windows (GOOGLE-DRIVE.md). Stops a half-set-up build. Never prints the values.
fn google_client() {
    let names = ["CAMVIEWER_GOOGLE_CLIENT_ID", "CAMVIEWER_GOOGLE_CLIENT_SECRET"];
    for name in names { println!("cargo:rerun-if-env-changed={name}") }
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() { return }
    let [id, secret] = names.map(|n| std::env::var(n).unwrap_or_default().trim().to_string());
    if id.is_empty() && secret.is_empty() {
        if std::env::var("PROFILE").is_ok_and(|p| p == "release") {
            println!("cargo:warning=Google sign-in is not built in: set {} and {}", names[0], names[1]);
        }
        return
    }
    let name = id.strip_suffix(".apps.googleusercontent.com").unwrap_or("");
    let good = name.split_once('-').is_some_and(|(n, rest)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) && !rest.is_empty())
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
    if !good || secret.is_empty() || secret.len() > 512 || !secret.bytes().all(|c| c.is_ascii_graphic()) {
        println!("cargo:warning=Set both {} and {} from one Google Desktop app client, or neither", names[0], names[1]);
        std::process::exit(1)
    }
}
