use std::env;
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;

#[path = "src/rstb_slice.rs"]
mod rstb_slice;

fn main() {
    let rel = "shaders/css_filter.rstb";
    println!("cargo:rerun-if-changed={rel}");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo provides OUT_DIR"));
    let profile = rstb_slice::TargetProfile::from_cargo_target();
    let raw = fs::read(rel).unwrap_or_else(|err| panic!("read {rel}: {err}"));
    let sliced = rstb_slice::slice_enveloped_rstb(&raw, profile, "css_filter.rstb");
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    encoder
        .write_all(&sliced)
        .unwrap_or_else(|err| panic!("compress {rel}: {err}"));
    let compressed = encoder
        .finish()
        .unwrap_or_else(|err| panic!("finish compressing {rel}: {err}"));
    fs::write(out_dir.join("css_filter.rstb.deflate"), compressed)
        .unwrap_or_else(|err| panic!("write css_filter.rstb.deflate: {err}"));
}
