fn main() {
    // Keep the editing model beside the executable so it is mapped only for an edit.
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let profile = out
        .ancestors()
        .find(|p| p.ends_with("build"))
        .unwrap()
        .parent()
        .unwrap();
    let dest = profile.join("rewrite");
    println!("cargo:rustc-env=WINFLOW_TEST_EDITOR={}", dest.display());
    std::fs::create_dir_all(&dest).unwrap();
    println!("cargo:rerun-if-changed=../.tools/rewrite");
    for item in std::fs::read_dir("../.tools/rewrite").expect("Run prepare-editor.ps1 first") {
        let item = item.unwrap();
        let target = dest.join(item.file_name());
        let src = item.metadata().unwrap();
        if src.is_file()
            && !target
                .metadata()
                .is_ok_and(|m| m.len() == src.len() && m.modified().ok() >= src.modified().ok())
        {
            std::fs::copy(item.path(), target).unwrap();
        }
    }
    println!("cargo:rerun-if-changed=native.cpp");
    cc::Build::new()
        .cpp(true)
        .file("native.cpp")
        .include("../.tools/whisper.cpp-1.9.6/include")
        .include("../.tools/whisper.cpp-1.9.6/ggml/include")
        .flag("/std:c++17")
        .flag("/EHsc")
        .compile("winflow_native");
    let native = std::path::Path::new("../.tools/whisper-build")
        .canonicalize()
        .expect("Run prepare-offline.ps1 first");
    for path in ["src", "ggml/src", "ggml/src/ggml-cpu"] {
        println!("cargo:rerun-if-changed={}", native.join(path).display());
        println!(
            "cargo:rustc-link-search=native={}",
            native.join(path).display()
        );
    }
    for lib in ["whisper", "ggml", "ggml-cpu", "ggml-base"] {
        println!("cargo:rustc-link-lib=static={lib}");
    }
    tauri_build::build()
}
