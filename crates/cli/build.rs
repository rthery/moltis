use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=ZVEC_LIB_DIR");
    let macos = env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos");
    if !macos || env::var_os("CARGO_FEATURE_ZVEC").is_none() {
        return;
    }
    // zvec-sys sets the rpath for its own targets only, so repeat it for ours.
    if let Some(dir) = env::var_os("ZVEC_LIB_DIR")
        .map(PathBuf::from)
        .or_else(downloaded_lib_dir)
    {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", dir.display());
    }
}

/// Newest `target/<profile>/build/zvec-rust-sys-*/out/zvec-prebuilt` (or source build).
fn downloaded_lib_dir() -> Option<PathBuf> {
    let out_dir = PathBuf::from(env::var_os("OUT_DIR")?);
    let build_dir = out_dir.ancestors().nth(2)?;
    fs::read_dir(build_dir)
        .ok()?
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("zvec-rust-sys-")
        })
        .flat_map(|entry| {
            ["zvec-prebuilt", "zvec-build/cmake-build/lib"]
                .map(|sub| entry.path().join("out").join(sub))
        })
        .filter_map(|dir| {
            let built = fs::metadata(dir.join("libzvec_c_api.dylib"))
                .and_then(|meta| meta.modified())
                .ok()?;
            Some((built, dir))
        })
        .max()
        .map(|(_, dir)| dir)
}
