//! The sync protocol's messages as they arrive on a stream: a 4-byte length,
//! then the Borsh bytes. The first input byte chooses a request or a
//! response; the rest is the stream. Reading never panics, a message that
//! decodes has exactly one encoding, and the peer addresses in a response
//! parse or are refused without panicking.

#![no_main]

use futures::executor::block_on;
use futures::io::Cursor;
use libfuzzer_sys::fuzz_target;
use libp2p::StreamProtocol;
use libp2p::request_response::Codec as _;
use sc_net::Multiaddr;
use sc_net::codec::Codec;
use sc_net::protocol::Response;

/// The message's bytes after the length.
fn body(stream: &[u8]) -> &[u8] {
    let length = u32::from_be_bytes(stream[..4].try_into().unwrap()) as usize;
    &stream[4..4 + length]
}

fuzz_target!(|data: &[u8]| {
    let Some((&kind, stream)) = data.split_first() else {
        return;
    };
    let protocol = StreamProtocol::new("/scarecrow/fuzz");
    let mut io = Cursor::new(stream);
    if kind % 2 == 0 {
        if let Ok(request) = block_on(Codec.read_request(&protocol, &mut io)) {
            assert_eq!(sc_primitives::encode(&request), body(stream));
        }
    } else if let Ok(response) = block_on(Codec.read_response(&protocol, &mut io)) {
        assert_eq!(sc_primitives::encode(&response), body(stream));
        if let Response::Peers(addresses) = response {
            for address in addresses {
                let _ = address.parse::<Multiaddr>();
            }
        }
    }
});
