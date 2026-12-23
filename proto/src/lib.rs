//! Public gRPC API of TransitMesh (`proto/transitmesh/v1/`).

pub mod v1 {
    tonic::include_proto!("transitmesh.v1");
}

/// Encoded `FileDescriptorSet` of the API, with comments, for reflection and
/// for the documentation page.
pub const FILE_DESCRIPTOR_SET: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/descriptors.bin"));
