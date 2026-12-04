use ampghost_protocol::{Incoming, PatchFormat, PatchImage, split_messages};

use crate::error::StoreError;

pub fn encode_syx(image: &PatchImage, format: &PatchFormat) -> Result<Vec<u8>, StoreError> {
    let packets = image.to_packets(format.temp_patch)?;
    Ok(packets
        .iter()
        .flat_map(|packet| packet.encode(&format.sysex))
        .collect())
}

pub fn decode_syx(bytes: &[u8], format: &'static PatchFormat) -> Result<PatchImage, StoreError> {
    let mut packets = Vec::new();
    for message in split_messages(bytes) {
        if let Incoming::Dt1(packet) = format.sysex.decode(message)? {
            packets.push(packet);
        }
    }
    Ok(PatchImage::from_packets(
        &format.patch_layout,
        format.temp_patch,
        &packets,
    )?)
}
