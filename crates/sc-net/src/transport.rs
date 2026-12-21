//! Which local address the node dials from.
//!
//! A machine with several addresses may run the node on one of them, and
//! then nothing the node does may show the others. libp2p's TCP transport
//! cannot promise that: it dials from the port it listens on, but leaves the
//! local address to the system, which picks the machine's main one. So when
//! every `--listen` names an address, this transport binds each connection
//! it dials to that address before connecting, and dials no address family
//! it has no address in. If the address cannot be bound, the dial fails.
//!
//! Every connection is dialed from a port the system picks, never from the
//! one the node listens on. After a connection closes, its pair of ports is
//! blocked for minutes. On Windows a dial from the listening port to the same
//! peer then fails until that time is over. The handshake says which port a
//! node listens on, so nothing needs the two to be the same.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};

use futures::FutureExt;
use futures::future::BoxFuture;
use libp2p::core::transport::{DialOpts, ListenerId, PortUse, TransportError, TransportEvent};
use libp2p::multiaddr::Protocol;
use libp2p::tcp::tokio::{TcpStream, Transport as Tcp};
use libp2p::{Multiaddr, Transport};

/// Where a connection to some address is dialed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Any address: the system picks.
    Any,
    /// This address only.
    From(IpAddr),
    /// No address fits, so it is not dialed.
    Nowhere,
}

/// Where to dial `target` from, for a node that listens on `listen`.
///
/// - Loopback addresses are dialed from the first loopback address the node
///   listens on, of the target's family, or from any if it listens on none:
///   so that nodes on one machine, each on a loopback address of its own,
///   are told apart as if they were machines of their own (DECISIONS.md,
///   Q152). Listening on one limits nothing else: no other machine sees it.
/// - A node that listens on every address of a family dials it from any.
/// - A node that listens on named addresses of a family dials from the first.
/// - A node that listens on named addresses, but on none of the target's
///   family, does not dial it.
pub fn source_for(listen: &[IpAddr], target: IpAddr) -> Source {
    if target.is_loopback() {
        return listen
            .iter()
            .find(|ip| ip.is_loopback() && ip.is_ipv4() == target.is_ipv4())
            .map_or(Source::Any, |ip| Source::From(*ip));
    }
    let outside = || listen.iter().filter(|ip| !ip.is_loopback());
    let mut family = outside().filter(|ip| ip.is_ipv4() == target.is_ipv4());
    if family.clone().any(IpAddr::is_unspecified) {
        return Source::Any;
    }
    if let Some(ip) = family.next() {
        return Source::From(*ip);
    }
    if outside().any(|ip| !ip.is_unspecified()) {
        Source::Nowhere
    } else {
        Source::Any
    }
}

/// Connects to `target` from `source`, on a port the system picks.
async fn connect_from(source: IpAddr, target: SocketAddr) -> io::Result<TcpStream> {
    let socket = match target {
        SocketAddr::V4(_) => tokio::net::TcpSocket::new_v4()?,
        SocketAddr::V6(_) => tokio::net::TcpSocket::new_v6()?,
    };
    socket.bind(SocketAddr::new(source, 0))?;
    let stream = socket.connect(target).await?;
    stream.set_nodelay(true)?;
    Ok(TcpStream(stream))
}

/// The IP address and TCP port of a multiaddress that holds only those.
pub(crate) fn socket_address(address: &Multiaddr) -> Option<SocketAddr> {
    let mut parts = address.iter();
    let ip = match parts.next()? {
        Protocol::Ip4(ip) => IpAddr::V4(ip),
        Protocol::Ip6(ip) => IpAddr::V6(ip),
        _ => return None,
    };
    let Protocol::Tcp(port) = parts.next()? else {
        return None;
    };
    match parts.next() {
        None | Some(Protocol::P2p(_)) => Some(SocketAddr::new(ip, port)),
        Some(_) => None,
    }
}

/// libp2p's TCP transport, dialing from the addresses the node listens on.
pub struct TcpFromListenAddress {
    tcp: Tcp,
    listen: Vec<IpAddr>,
}

impl TcpFromListenAddress {
    /// The transport of a node that listens on `listen`.
    pub fn new(config: libp2p::tcp::Config, listen: &[Multiaddr]) -> TcpFromListenAddress {
        TcpFromListenAddress {
            tcp: Tcp::new(config),
            listen: listen
                .iter()
                .filter_map(socket_address)
                .map(|address| address.ip())
                .collect(),
        }
    }
}

impl Transport for TcpFromListenAddress {
    type Output = TcpStream;
    type Error = io::Error;
    type ListenerUpgrade = <Tcp as Transport>::ListenerUpgrade;
    type Dial = BoxFuture<'static, io::Result<TcpStream>>;

    fn listen_on(
        &mut self,
        id: ListenerId,
        address: Multiaddr,
    ) -> Result<(), TransportError<io::Error>> {
        self.tcp.listen_on(id, address)
    }

    fn remove_listener(&mut self, id: ListenerId) -> bool {
        self.tcp.remove_listener(id)
    }

    fn dial(
        &mut self,
        address: Multiaddr,
        options: DialOpts,
    ) -> Result<Self::Dial, TransportError<io::Error>> {
        let Some(target) = socket_address(&address) else {
            return Err(TransportError::MultiaddrNotSupported(address));
        };
        match source_for(&self.listen, target.ip()) {
            Source::Any => {
                let options = DialOpts {
                    port_use: PortUse::New,
                    ..options
                };
                Ok(self.tcp.dial(address, options)?.boxed())
            }
            Source::From(ip) => Ok(connect_from(ip, target).boxed()),
            Source::Nowhere => Err(TransportError::MultiaddrNotSupported(address)),
        }
    }

    fn poll(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<TransportEvent<Self::ListenerUpgrade, io::Error>> {
        Pin::new(&mut self.tcp).poll(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ips(list: &[&str]) -> Vec<IpAddr> {
        list.iter().map(|ip| ip.parse().unwrap()).collect()
    }

    fn source(listen: &[&str], target: &str) -> Source {
        source_for(&ips(listen), target.parse().unwrap())
    }

    #[test]
    fn a_node_on_one_address_dials_from_it_and_no_other_family() {
        let named = Source::From("192.0.2.1".parse().unwrap());
        assert_eq!(source(&["192.0.2.1"], "198.51.100.7"), named);
        assert_eq!(source(&["192.0.2.1"], "2001:db8::7"), Source::Nowhere);
        let named = Source::From("2001:db8::1".parse().unwrap());
        assert_eq!(source(&["2001:db8::1"], "2001:db8::7"), named);
        assert_eq!(source(&["2001:db8::1"], "198.51.100.7"), Source::Nowhere);
        // A loopback address beside it changes nothing.
        let both = ["127.0.0.1", "192.0.2.1"];
        let named = Source::From("192.0.2.1".parse().unwrap());
        assert_eq!(source(&both, "198.51.100.7"), named);
        assert_eq!(source(&both, "2001:db8::7"), Source::Nowhere);
    }

    #[test]
    fn a_node_on_every_address_dials_from_any() {
        for target in ["198.51.100.7", "2001:db8::7", "127.0.0.1"] {
            assert_eq!(source(&["0.0.0.0"], target), Source::Any);
            assert_eq!(source(&["0.0.0.0", "::"], target), Source::Any);
        }
        for target in ["198.51.100.7", "2001:db8::7"] {
            assert_eq!(source(&["127.0.0.1"], target), Source::Any);
        }
        assert_eq!(source(&["192.0.2.1"], "127.0.0.1"), Source::Any);
    }

    #[test]
    fn a_node_on_a_loopback_address_dials_loopback_from_it() {
        let named = Source::From("127.0.5.1".parse().unwrap());
        assert_eq!(source(&["127.0.5.1"], "127.0.0.1"), named);
        assert_eq!(source(&["192.0.2.1", "127.0.5.1"], "127.0.9.1"), named);
        assert_eq!(source(&["127.0.5.1"], "::1"), Source::Any);
    }

    /// Listens with `transport`, dials a peer, closes, and dials it again at
    /// once. Returns the listening port, and for each dial the port it came
    /// from or its error.
    async fn dial_close_and_dial_again<T>(
        mut transport: T,
    ) -> (u16, Vec<Result<u16, io::ErrorKind>>)
    where
        T: Transport<Output = TcpStream, Error = io::Error> + Unpin,
        T::Dial: Send,
    {
        use futures::AsyncWriteExt;
        transport
            .listen_on(ListenerId::next(), "/ip4/127.0.0.1/tcp/0".parse().unwrap())
            .unwrap();
        let own = loop {
            let next = std::future::poll_fn(|cx| Pin::new(&mut transport).poll(cx));
            if let TransportEvent::NewAddress { listen_addr, .. } = next.await {
                break socket_address(&listen_addr).unwrap().port();
            }
        };
        let peer = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = peer.local_addr().unwrap().port();
        let address: Multiaddr = format!("/ip4/127.0.0.1/tcp/{port}").parse().unwrap();
        let mut from = Vec::new();
        for _ in 0..3 {
            let options = DialOpts {
                role: libp2p::core::Endpoint::Dialer,
                port_use: PortUse::Reuse,
            };
            match transport.dial(address.clone(), options).unwrap().await {
                Ok(mut stream) => {
                    let (accepted, seen) = peer.accept().await.unwrap();
                    from.push(Ok(seen.port()));
                    // The side that closes first keeps the ports blocked.
                    stream.close().await.unwrap();
                    accepted.readable().await.unwrap();
                    assert_eq!(accepted.try_read(&mut [0; 8]).unwrap(), 0);
                }
                Err(error) => from.push(Err(error.kind())),
            }
        }
        (own, from)
    }

    #[tokio::test]
    async fn a_peer_can_be_dialed_again_at_once() {
        let listen = ["/ip4/127.0.0.1/tcp/0".parse().unwrap()];
        let ours = TcpFromListenAddress::new(libp2p::tcp::Config::default(), &listen);
        let (own, from) = dial_close_and_dial_again(ours).await;
        assert!(
            from.iter().all(|port| port.is_ok_and(|port| port != own)),
            "{from:?}"
        );
    }

    /// Why the node does not dial from the port it listens on.
    #[cfg(windows)]
    #[tokio::test]
    async fn windows_refuses_a_second_dial_from_the_listening_port() {
        let tcp = Tcp::new(libp2p::tcp::Config::default());
        let (own, from) = dial_close_and_dial_again(tcp).await;
        assert_eq!(from[0], Ok(own));
        assert!(from[1].is_err(), "{from:?}");
    }

    /// Linux answers on all of 127.0.0.0/8, so one machine shows the source
    /// address a connection arrives from.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_connection_arrives_from_the_address_it_is_bound_to() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = listener.local_addr().unwrap();
        for ip in ips(&["127.0.0.2", "127.0.0.3"]) {
            let _stream = connect_from(ip, target).await.unwrap();
            let (_, seen) = listener.accept().await.unwrap();
            assert_eq!(seen.ip(), ip);
        }
        // An address this machine does not have: no connection at all.
        let absent = "192.0.2.1".parse().unwrap();
        assert!(connect_from(absent, target).await.is_err());
    }
}
