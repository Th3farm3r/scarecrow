//! How requests and responses travel: a 4-byte big-endian length, then the
//! Borsh bytes. A message over its limit is refused before it is read.

use std::io;

use borsh::BorshDeserialize;
use futures::prelude::*;
use libp2p::StreamProtocol;
use libp2p::request_response;

use crate::protocol::{
    MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES, Request, Response, max_response_bytes,
};

/// The codec of the sync protocol.
#[derive(Clone, Copy, Debug, Default)]
pub struct Codec;

fn over_limit() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "a message is over its size limit",
    )
}

async fn read_message<T, M>(io: &mut T, limit: usize) -> io::Result<M>
where
    T: AsyncRead + Unpin + Send,
    M: BorshDeserialize,
{
    let mut length = [0u8; 4];
    io.read_exact(&mut length).await?;
    let length = u32::from_be_bytes(length) as usize;
    if length > limit {
        return Err(over_limit());
    }
    let mut bytes = vec![0u8; length];
    io.read_exact(&mut bytes).await?;
    sc_primitives::decode(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))
}

async fn write_message<T>(io: &mut T, bytes: Vec<u8>, limit: usize) -> io::Result<()>
where
    T: AsyncWrite + Unpin + Send,
{
    if bytes.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a message is over its size limit",
        ));
    }
    let length = u32::try_from(bytes.len()).expect("the limit fits in 32 bits");
    io.write_all(&length.to_be_bytes()).await?;
    io.write_all(&bytes).await?;
    io.close().await
}

impl request_response::Codec for Codec {
    type Protocol = StreamProtocol;
    type Request = Request;
    type Response = Response;

    async fn read_request<T>(&mut self, _: &Self::Protocol, io: &mut T) -> io::Result<Request>
    where
        T: AsyncRead + Unpin + Send,
    {
        read_message(io, MAX_REQUEST_BYTES).await
    }

    async fn read_response<T>(&mut self, _: &Self::Protocol, io: &mut T) -> io::Result<Response>
    where
        T: AsyncRead + Unpin + Send,
    {
        // The first byte names the kind of answer, and each kind has a limit
        // of its own (DECISIONS.md, Q151). Nothing more is read past it.
        let mut length = [0u8; 4];
        io.read_exact(&mut length).await?;
        let length = u32::from_be_bytes(length) as usize;
        if length == 0 || length > MAX_RESPONSE_BYTES {
            return Err(over_limit());
        }
        let mut kind = [0u8; 1];
        io.read_exact(&mut kind).await?;
        if length > max_response_bytes(kind[0]) {
            return Err(over_limit());
        }
        let mut bytes = vec![0u8; length];
        bytes[0] = kind[0];
        io.read_exact(&mut bytes[1..]).await?;
        sc_primitives::decode(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))
    }

    async fn write_request<T>(
        &mut self,
        _: &Self::Protocol,
        io: &mut T,
        request: Request,
    ) -> io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        write_message(io, sc_primitives::encode(&request), MAX_REQUEST_BYTES).await
    }

    async fn write_response<T>(
        &mut self,
        _: &Self::Protocol,
        io: &mut T,
        response: Response,
    ) -> io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        write_message(io, sc_primitives::encode(&response), MAX_RESPONSE_BYTES).await
    }
}

#[cfg(test)]
mod tests {
    use futures::executor::block_on;
    use futures::io::Cursor;
    use request_response::Codec as _;

    use super::*;
    use crate::protocol::sync_protocol;

    fn protocol() -> StreamProtocol {
        StreamProtocol::try_from_owned(sync_protocol(
            sc_primitives::Network::Testnet,
            &sc_primitives::Hash256::ZERO,
        ))
        .unwrap()
    }

    #[test]
    fn a_request_reads_back_as_written() {
        let request = Request::Shares(vec![sc_primitives::Hash256::ZERO; 3]);
        let mut buffer = Cursor::new(Vec::new());
        block_on(Codec.write_request(&protocol(), &mut buffer, request.clone())).unwrap();
        let mut reader = Cursor::new(buffer.into_inner());
        let read = block_on(Codec.read_request(&protocol(), &mut reader)).unwrap();
        assert_eq!(read, request);
    }

    #[test]
    fn a_message_over_its_size_limit_is_rejected_before_it_is_read() {
        let length = u32::try_from(MAX_REQUEST_BYTES + 1).unwrap();
        let mut reader = Cursor::new(length.to_be_bytes().to_vec());
        let error = block_on(Codec.read_request(&protocol(), &mut reader)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_message_with_bytes_left_over_is_rejected() {
        let mut bytes = sc_primitives::encode(&Request::Peers);
        bytes.push(0);
        let mut framed = u32::try_from(bytes.len()).unwrap().to_be_bytes().to_vec();
        framed.extend(bytes);
        let mut reader = Cursor::new(framed);
        assert!(block_on(Codec.read_request(&protocol(), &mut reader)).is_err());
    }

    fn framed(response: &Response) -> Vec<u8> {
        let bytes = sc_primitives::encode(response);
        let mut framed = u32::try_from(bytes.len()).unwrap().to_be_bytes().to_vec();
        framed.extend(bytes);
        framed
    }

    /// The audit's case (network F15): any answer could be as large as
    /// eight whole blocks. A handshake with an agent of 100 kB, 100,000
    /// peer addresses and 200 shares in a chain each fit under that, and
    /// were decoded and kept.
    #[test]
    fn each_kind_of_answer_has_a_size_limit_of_its_own() {
        let handshake = crate::protocol::Handshake {
            protocol_version: crate::protocol::PROTOCOL_VERSION,
            chain_id: 2,
            agent: "a".repeat(100_000),
            best_block_height: 0,
            best_share_height: 0,
            best_block_work: 0,
            listen_port: 0,
        };
        let share = sc_primitives::Share {
            header: sc_primitives::ShareHeader {
                version: 1,
                chain_id: 2,
                share_height: 1,
                prev_share: sc_primitives::Hash256::ZERO,
                uncles: sc_primitives::Uncles::new(vec![sc_primitives::Hash256::ZERO; 3]).unwrap(),
                miner: sc_primitives::Address {
                    scheme_id: 3,
                    key_hash: [0; 32],
                },
                share_difficulty: 1,
                timestamp: 0,
                block_commitment: sc_primitives::Hash256::ZERO,
                nonce: 0,
            },
            candidate: sc_primitives::BlockCandidate {
                height: 1,
                prev_block: sc_primitives::Hash256::ZERO,
                tx_root: sc_primitives::Hash256::ZERO,
                state_root: sc_primitives::Hash256::ZERO,
                block_difficulty: 1,
            },
        };
        assert!(sc_primitives::encode(&share).len() <= crate::protocol::MAX_SHARE_BYTES);
        for response in [
            Response::Handshake(handshake),
            Response::Peers(vec![String::new(); 100_000]),
            Response::ShareChain(vec![share; 200]),
        ] {
            let mut reader = Cursor::new(framed(&response));
            let read = block_on(Codec.read_response(&protocol(), &mut reader));
            assert!(read.is_err(), "read: {:?}", read.map(|_| ()));
        }
    }

    #[test]
    fn the_first_byte_of_an_answer_names_its_kind_as_the_limits_expect() {
        use crate::protocol::{Handshake, max_response_bytes};
        let handshake = Handshake {
            protocol_version: 1,
            chain_id: 2,
            agent: String::new(),
            best_block_height: 0,
            best_share_height: 0,
            best_block_work: 0,
            listen_port: 0,
        };
        let kinds = [
            (Response::Handshake(handshake), 1_024),
            (Response::Headers(Vec::new()), 5 + 64 * 512),
            (Response::Blocks(Vec::new()), MAX_RESPONSE_BYTES),
            (Response::Shares(Vec::new()), 5 + 128 * 512),
            (Response::ShareChain(Vec::new()), 5 + 128 * 512),
            (Response::Peers(Vec::new()), 5 + 32 * 260),
            (Response::Refused, 1),
        ];
        for (response, limit) in kinds {
            let kind = sc_primitives::encode(&response)[0];
            assert_eq!(max_response_bytes(kind), limit, "{response:?}");
        }
    }

    #[test]
    fn a_request_too_large_to_send_is_not_sent() {
        let request = Request::Shares(vec![
            sc_primitives::Hash256::ZERO;
            MAX_REQUEST_BYTES / 32 + 1
        ]);
        let mut buffer = Cursor::new(Vec::new());
        assert!(block_on(Codec.write_request(&protocol(), &mut buffer, request)).is_err());
        assert!(buffer.into_inner().is_empty());
    }
}
