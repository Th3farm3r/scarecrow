//! How requests and responses travel: a 4-byte big-endian length, then the
//! Borsh bytes. A message over its limit is refused before it is read.

use std::io;

use borsh::BorshDeserialize;
use futures::prelude::*;
use libp2p::StreamProtocol;
use libp2p::request_response;

use crate::protocol::{MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES, Request, Response};

/// The codec of the sync protocol.
#[derive(Clone, Copy, Debug, Default)]
pub struct Codec;

async fn read_message<T, M>(io: &mut T, limit: usize) -> io::Result<M>
where
    T: AsyncRead + Unpin + Send,
    M: BorshDeserialize,
{
    let mut length = [0u8; 4];
    io.read_exact(&mut length).await?;
    let length = u32::from_be_bytes(length) as usize;
    if length > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a message is over its size limit",
        ));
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
        read_message(io, MAX_RESPONSE_BYTES).await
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
