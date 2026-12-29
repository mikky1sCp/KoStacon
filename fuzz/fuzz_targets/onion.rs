#![no_main]
//! Fuzz `.onion`/host:port parsing. Only syntactic helpers are called so
//! arbitrary input cannot trigger DNS resolution.

use kostacon_net::transport::{is_onion_addr, is_onion_host, split_host_port};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let _ = is_onion_host(&text);
    let _ = is_onion_addr(&text);
    if let Some((host, port)) = split_host_port(&text) {
        let _ = is_onion_host(&host);
        let _ = port;
    }
});
