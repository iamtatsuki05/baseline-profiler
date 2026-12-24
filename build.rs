fn main() {
    println!("cargo:rerun-if-changed=web/dist");
    assert!(
        std::path::Path::new("web/dist/index.html").is_file(),
        "Build the UI first: cd web && bun install --frozen-lockfile && bun run build"
    );
}
