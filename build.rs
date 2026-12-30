use std::{env, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=web/dist");
    assert!(
        Path::new("web/dist/index.html").is_file(),
        "Build the web assets first with make build-web"
    );
    println!("cargo:rustc-check-cfg=cfg(python_trace)");
    println!("cargo:rerun-if-changed=src/python_trace");
    let target = env::var("TARGET").unwrap();
    let machine = match target.as_str() {
        "x86_64-unknown-linux-gnu" | "x86_64-apple-darwin" => "x86_64",
        "aarch64-unknown-linux-gnu" => "aarch64",
        "aarch64-apple-darwin" => "arm64",
        _ => return,
    };
    // Use the symbols of the target Python process. A link to the build
    // machine's libpython can load a second, incompatible interpreter.
    let mut build = Command::new(env::var_os("RUSTC").unwrap());
    build.args([
        "--edition=2024",
        "--crate-name=prof_trace",
        "--crate-type=cdylib",
        "-Copt-level=3",
        "-Cstrip=symbols",
        "--target",
        &target,
    ]);
    let flags = env::var("CARGO_ENCODED_RUSTFLAGS").unwrap();
    build.args(
        flags
            .split('\x1f')
            .filter(|s| s.starts_with("--remap-path-prefix=")),
    );
    if target.ends_with("-apple-darwin") {
        // ld otherwise records the absolute build directory in LC_ID_DYLIB.
        build.args([
            "-Clink-arg=-Wl,-undefined,dynamic_lookup",
            "-Clink-arg=-Wl,-install_name,@rpath/_trace.so",
        ]);
    }
    if let Some(linker) = env::var_os("RUSTC_LINKER") {
        build
            .arg("-C")
            .arg(format!("linker={}", linker.to_string_lossy()));
    }
    let output = Path::new(&env::var_os("OUT_DIR").unwrap()).join("_trace.so");
    let status = build
        .arg("src/python_trace/lib.rs")
        .arg("-o")
        .arg(output)
        .status()
        .unwrap();
    assert!(status.success(), "cannot compile CPython trace recorder");
    println!("cargo:rustc-cfg=python_trace");
    println!("cargo:rustc-env=PROF_PYTHON_ARCH={machine}");
}
