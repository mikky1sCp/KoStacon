#![no_main]
//! Feed arbitrary bytes into the P2P `FrameReader`: 4-byte big-endian length
//! prefix, `MAX_FRAME_BYTES` cap, JSON `Message` decode. Must never panic and
//! must never decode to a frame larger than the input.

use kostacon_net::protocol::{encode_frame, FrameReader};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut reader = FrameReader::new();
    reader.push(data);
    loop {
        match reader.next_frame() {
            Ok(Some(msg)) => {
                if let Ok(re) = encode_frame(&msg) {
                    assert!(re.len() <= data.len());
                }
            }
            Ok(None) | Err(_) => break,
        }
    }
});
