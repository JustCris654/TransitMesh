//! Compiles the GTFS Realtime messages with a Rust protobuf compiler, so a
//! build needs no `protoc`. `proto/gtfs-realtime.proto` is the unchanged file of
//! <https://github.com/google/transit> (Apache 2.0).

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto");
    let descriptors = protox::compile(["gtfs-realtime.proto"], ["proto"])?;
    // An entity has one of these: together in place they need 1.7 kB, also for an
    // entity of two bytes on the wire.
    let mut config = prost_build::Config::new();
    for field in ["trip_update", "vehicle", "alert", "shape", "stop", "trip_modifications"] {
        config.boxed(format!(".transit_realtime.FeedEntity.{field}"));
    }
    config.compile_fds(descriptors)?;
    Ok(())
}
