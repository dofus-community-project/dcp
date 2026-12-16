use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    languages();
    tauri_build::build()
}

/// Embeds every catalogue of `locales/` and every declaration of what is listened to that goes
/// with it (`definitions/listened.json` for French, `definitions/listened.{code}.json` for the
/// others): a language is added by adding its files, and nothing else (see `src/i18n.rs`).
fn languages() {
    let here = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("the crate's folder"));
    let (locales, definitions) = (here.join("locales"), here.join("../../definitions"));
    println!("cargo:rerun-if-changed={}", locales.display());
    println!("cargo:rerun-if-changed={}", definitions.display());
    let mut codes: Vec<String> = fs::read_dir(&locales)
        .expect("the catalogues")
        .filter_map(|entry| entry.ok()?.path().file_name()?.to_str()?.strip_suffix(".json").map(str::to_owned))
        .collect();
    codes.sort();
    let embed = |file: &Path| format!("include_str!({:?})", file.display().to_string());
    let mut out = String::from("/// Each language's catalogue, as (code, text).\npub const CATALOGS: &[(&str, &str)] = &[\n");
    for code in &codes {
        out += &format!("    ({code:?}, {}),\n", embed(&locales.join(format!("{code}.json"))));
    }
    out += "];\n\n/// Each language's declaration of what is listened to, as (code, text).\npub const LISTENED: &[(&str, &str)] = &[\n";
    for code in &codes {
        let file = definitions.join(if code == "fr" { "listened.json".to_owned() } else { format!("listened.{code}.json") });
        if file.is_file() {
            out += &format!("    ({code:?}, {}),\n", embed(&file));
        }
    }
    out += "];\n";
    fs::write(PathBuf::from(env::var_os("OUT_DIR").expect("the build's folder")).join("languages.rs"), out).expect("the list of languages written");
}
