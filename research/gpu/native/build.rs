fn main() {
    // CUDA kernels register at load time, even if the linker sees only CPU entry points.
    println!("cargo:rustc-link-arg=-Wl,--no-as-needed,-ltorch_cuda,--as-needed");
}
