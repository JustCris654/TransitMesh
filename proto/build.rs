//! Compiles `transitmesh/v1/*.proto` with a Rust protobuf compiler, so a build
//! needs no `protoc`.

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let files = ["common", "mobility", "planner", "realtime", "sharing"].map(|f| format!("transitmesh/v1/{f}.proto"));
    println!("cargo:rerun-if-changed=transitmesh");
    // `compile` keeps the comments: the API documentation page shows them.
    let descriptors = protox::compile(&files, ["."])?;
    let out = PathBuf::from(std::env::var("OUT_DIR")?).join("descriptors.bin");
    std::fs::write(out, protox::prost::Message::encode_to_vec(&descriptors))?;
    tonic_prost_build::configure().compile_fds(descriptors)?;
    Ok(())
}
