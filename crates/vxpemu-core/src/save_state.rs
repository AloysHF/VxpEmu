//! Save-state serialization for the emulator core.
//!
//! A snapshot is a bincode encoding of the whole [`VxpMachine`] state,
//! compressed with LZ4 and guarded by a versioned header plus a CRC32
//! checksum, so corrupted or mismatched states are rejected before use. The
//! checksum binds the snapshot to the running package: a state saved for one
//! application refuses to load into another.

use crate::emulator::VxpMachine;
use crate::error::VxpError;

const MAGIC: &[u8; 8] = b"VXPEMST\0";
// Bumped when the serialized machine layout changes.
const VERSION: u32 = 6;
const VERSION_BEFORE_TEXT_CLIP: u32 = 5;
const VERSION_BEFORE_FILE_SELECTOR: u32 = 4;
const HEADER_SIZE: usize = 24;
/// Fixed capacity required by the libretro serialization API. Guest RAM
/// dominates the payload; LZ4 keeps typical snapshots far below the cap.
pub const SERIALIZED_SIZE: usize = 32 * 1024 * 1024;
const MAX_DECODED_SIZE: usize = 32 * 1024 * 1024;

/// Checksum of the running package's payload; a snapshot must match it.
pub fn content_crc32(machine: &VxpMachine) -> u32 {
    crc32fast::hash(&machine.package().payload)
}

/// Encode a machine snapshot into a fixed-capacity buffer (libretro contract).
pub fn encode_machine(machine: &VxpMachine, output: &mut [u8]) -> Result<(), VxpError> {
    let decoded = bincode::serialize(machine)
        .map_err(|e| VxpError::SaveState(format!("save-state encode: {e}")))?;
    if decoded.len() > MAX_DECODED_SIZE {
        return Err(VxpError::SaveState(
            "save-state snapshot too large".to_string(),
        ));
    }
    let payload = lz4_flex::block::compress(&decoded);
    if payload.len() > output.len().saturating_sub(HEADER_SIZE) {
        return Err(VxpError::SaveState(
            "save-state buffer too small".to_string(),
        ));
    }

    output.fill(0);
    output[..8].copy_from_slice(MAGIC);
    output[8..12].copy_from_slice(&VERSION.to_le_bytes());
    output[12..16].copy_from_slice(&content_crc32(machine).to_le_bytes());
    output[16..20].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    output[20..24].copy_from_slice(&crc32fast::hash(&payload).to_le_bytes());
    output[HEADER_SIZE..HEADER_SIZE + payload.len()].copy_from_slice(&payload);
    Ok(())
}

/// Decode a machine snapshot, rejecting states from other packages or builds.
///
/// `expected_content_crc32` must be the checksum of the currently loaded
/// package; a snapshot taken from different content is refused.
pub fn decode_machine(input: &[u8], expected_content_crc32: u32) -> Result<VxpMachine, VxpError> {
    if input.len() < HEADER_SIZE {
        return Err(VxpError::SaveState("save-state truncated".to_string()));
    }
    if &input[..8] != MAGIC {
        return Err(VxpError::SaveState("save-state bad signature".to_string()));
    }
    let version = u32::from_le_bytes(input[8..12].try_into().unwrap());
    if !matches!(
        version,
        VERSION | VERSION_BEFORE_TEXT_CLIP | VERSION_BEFORE_FILE_SELECTOR
    ) {
        return Err(VxpError::SaveState(format!(
            "save-state unsupported version {version}"
        )));
    }
    let state_content_crc = u32::from_le_bytes(input[12..16].try_into().unwrap());
    if state_content_crc != expected_content_crc32 {
        return Err(VxpError::SaveState(
            "save-state belongs to different content".to_string(),
        ));
    }
    let payload_crc = u32::from_le_bytes(input[20..24].try_into().unwrap());
    let payload_len = u32::from_le_bytes(input[16..20].try_into().unwrap()) as usize;
    let end = HEADER_SIZE
        .checked_add(payload_len)
        .ok_or_else(|| VxpError::SaveState("save-state bad length".to_string()))?;
    if end > input.len() {
        return Err(VxpError::SaveState(
            "save-state truncated payload".to_string(),
        ));
    }
    let payload = &input[HEADER_SIZE..end];
    if crc32fast::hash(payload) != payload_crc {
        return Err(VxpError::SaveState(
            "save-state checksum mismatch".to_string(),
        ));
    }
    let mut decoded = lz4_flex::block::decompress(payload, MAX_DECODED_SIZE)
        .map_err(|_| VxpError::SaveState("save-state decompress failed".to_string()))?;
    // Bincode encodes None as zero for the trailing fields absent in older states.
    decoded.extend_from_slice(match version {
        VERSION_BEFORE_FILE_SELECTOR => &[0, 0, 0],
        VERSION_BEFORE_TEXT_CLIP => &[0],
        _ => &[],
    });
    let machine: VxpMachine = bincode::deserialize(&decoded)
        .map_err(|_| VxpError::SaveState("save-state decode failed".to_string()))?;
    Ok(machine)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{PackageInfo, PackageKind};

    /// Minimal ELF32 LE ARM image with one PT_LOAD segment.
    fn minimal_elf() -> Vec<u8> {
        let data = [0u8; 4];
        let mut image = vec![0u8; 52 + 32 + data.len()];
        image[0..4].copy_from_slice(&[0x7F, b'E', b'L', b'F']);
        image[4] = 1; // ELFCLASS32
        image[5] = 1; // little-endian
        image[6] = 1; // EV_CURRENT
        image[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        image[18..20].copy_from_slice(&40u16.to_le_bytes()); // EM_ARM
        image[24..28].copy_from_slice(&0u32.to_le_bytes()); // entry
        image[28..32].copy_from_slice(&52u32.to_le_bytes()); // e_phoff
        image[42..44].copy_from_slice(&32u16.to_le_bytes()); // e_phentsize
        image[44..46].copy_from_slice(&1u16.to_le_bytes()); // e_phnum
        let ph = 52;
        image[ph..ph + 4].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
        image[ph + 4..ph + 8].copy_from_slice(&84u32.to_le_bytes()); // p_offset
        image[ph + 12..ph + 16].copy_from_slice(&0u32.to_le_bytes()); // vaddr
        image[ph + 16..ph + 20].copy_from_slice(&4u32.to_le_bytes()); // filesz
        image[ph + 20..ph + 24].copy_from_slice(&4u32.to_le_bytes()); // memsz
        image[ph + 24..ph + 28].copy_from_slice(&6u32.to_le_bytes()); // RW
        image[84..88].copy_from_slice(&data);
        image
    }

    fn test_machine() -> VxpMachine {
        VxpMachine::new(PackageInfo::new(PackageKind::Elf, minimal_elf())).unwrap()
    }

    #[test]
    fn round_trips_a_machine_snapshot() {
        let machine = test_machine();
        let crc = content_crc32(&machine);
        let mut buffer = vec![0u8; SERIALIZED_SIZE];
        encode_machine(&machine, &mut buffer).unwrap();
        let restored = decode_machine(&buffer, crc).unwrap();
        assert_eq!(restored.frames(), machine.frames());
        assert_eq!(restored.cpu().regs, machine.cpu().regs);
        assert_eq!(content_crc32(&restored), crc);
    }

    #[test]
    fn reads_older_snapshots() {
        let machine = test_machine();
        let layout = bincode::serialize(&machine).unwrap();
        let crc = content_crc32(&machine);
        for (version, missing_bytes) in [
            (VERSION_BEFORE_FILE_SELECTOR, 3),
            (VERSION_BEFORE_TEXT_CLIP, 1),
        ] {
            let payload = lz4_flex::block::compress(&layout[..layout.len() - missing_bytes]);
            let mut state = MAGIC.to_vec();
            state.extend_from_slice(&version.to_le_bytes());
            state.extend_from_slice(&crc.to_le_bytes());
            state.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            state.extend_from_slice(&crc32fast::hash(&payload).to_le_bytes());
            state.extend_from_slice(&payload);
            let restored = decode_machine(&state, crc).unwrap();
            assert_eq!(restored.cpu().regs, machine.cpu().regs);
        }
    }

    #[test]
    fn restores_runtime_progress_not_just_boot_state() {
        let mut machine = test_machine();
        for _ in 0..3 {
            machine.run_frame();
        }
        let frames_after_run = machine.frames();
        let pc_after_run = machine.cpu().pc();
        assert!(frames_after_run > 0);

        let crc = content_crc32(&machine);
        let mut buffer = vec![0u8; SERIALIZED_SIZE];
        encode_machine(&machine, &mut buffer).unwrap();
        let restored = decode_machine(&buffer, crc).unwrap();
        assert_eq!(restored.frames(), frames_after_run);
        assert_eq!(restored.cpu().pc(), pc_after_run);
        // Resuming continues from the restored frame counter.
        let mut resumed = restored;
        resumed.run_frame();
        assert_eq!(resumed.frames(), frames_after_run + 1);
    }

    #[test]
    fn rejects_a_corrupted_snapshot() {
        let machine = test_machine();
        let crc = content_crc32(&machine);
        let mut buffer = vec![0u8; SERIALIZED_SIZE];
        encode_machine(&machine, &mut buffer).unwrap();
        buffer[HEADER_SIZE + 3] ^= 0xFF;
        assert!(decode_machine(&buffer, crc).is_err());
    }

    #[test]
    fn rejects_a_snapshot_from_different_content() {
        let machine = test_machine();
        let mut buffer = vec![0u8; SERIALIZED_SIZE];
        encode_machine(&machine, &mut buffer).unwrap();
        assert!(decode_machine(&buffer, content_crc32(&machine) ^ 0x1).is_err());
    }

    #[test]
    fn rejects_a_truncated_snapshot() {
        assert!(decode_machine(&[0u8; 4], 0).is_err());
    }
}
