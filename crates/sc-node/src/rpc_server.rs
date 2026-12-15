//! The addresses that serve the RPC, over HTTP and WebSocket, and who may
//! call them.
//!
//! - The local address serves every method. It is always a loopback address,
//!   and every request must carry the cookie token that the node writes to
//!   its data directory at each start, as `Authorization: Bearer <token>`.
//! - The public address serves the read methods only, without a token. On an
//!   address that is not loopback it speaks TLS only, with the certificate
//!   and key it is given.
//!
//! The public address holds at most 256 WebSockets, and 8 from one IP
//! address.
//!
//! Every address refuses a request whose Host header is not a name or an
//! address it serves, so a web page cannot reach the node by pointing its
//! own name at it (DNS rebinding). No answer carries a CORS header, so a
//! browser does not let another site's page read one.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use http::header::{AUTHORIZATION, HOST};
use http::uri::Authority;
use http::{HeaderMap, Request, Response, StatusCode};
use jsonrpsee::server::{
    HttpBody, Methods, PingConfig, Server, ServerConfig, ServerHandle, StopHandle,
    serve_with_graceful_shutdown, stop_channel, ws,
};
use sc_crypto::sha3_256;
use sc_net::peers::BanTarget;
use sc_primitives::constants::RPC_COOKIE_FILE;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls;
use tokio_rustls::rustls::crypto::aws_lc_rs::default_provider;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use tokio_rustls::rustls::version::TLS13;
use tower::Service;

use crate::rpc::{Access, RpcContext, module};

/// How long a client may take to finish the TLS handshake.
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long to wait after a connection could not be accepted, for example
/// because the process has too many open files.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

/// The most WebSockets the public address holds at once.
pub const MAX_PUBLIC_WEBSOCKETS: usize = 256;

/// The most WebSockets one IP address holds at once on the public address.
pub const MAX_PUBLIC_WEBSOCKETS_PER_IP: usize = 8;

/// The most requests an address answers at once, beside open WebSockets.
const MAX_REQUESTS_AT_ONCE: u32 = 100;

// ---- The cookie token ----

/// The token every request to the local address must carry.
#[derive(Clone)]
pub struct Cookie {
    token: String,
}

impl Cookie {
    /// Draws a new token and writes it to [`RPC_COOKIE_FILE`] in `data_dir`,
    /// in place of the one from the last start. On Unix only the file's
    /// owner can read it.
    pub fn create(data_dir: &Path) -> io::Result<Cookie> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
        let token = hex::encode(bytes);

        // A new file each time, so that it never takes over the permissions
        // of an old one, and a rename, so that no one reads half a token.
        let temporary = data_dir.join(format!("{RPC_COOKIE_FILE}.new"));
        match std::fs::remove_file(&temporary) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        restrict_to_owner(&mut options);
        options.open(&temporary)?.write_all(token.as_bytes())?;
        std::fs::rename(&temporary, data_dir.join(RPC_COOKIE_FILE))?;
        Ok(Cookie { token })
    }

    /// The value of the Authorization header that carries the token.
    pub fn header_value(&self) -> String {
        format!("Bearer {}", self.token)
    }

    /// Whether the request carries the token. The two values are compared by
    /// their hashes, so the time taken tells nothing about the token.
    fn is_in(&self, headers: &HeaderMap) -> bool {
        let mut given = headers.get_all(AUTHORIZATION).iter();
        let (Some(value), None) = (given.next(), given.next()) else {
            return false;
        };
        sha3_256(value.as_bytes()) == sha3_256(self.header_value().as_bytes())
    }
}

/// Makes a file that is about to be created readable by its owner only.
/// Windows has no such mode: there a file in the user's profile is private
/// by default.
#[cfg(unix)]
fn restrict_to_owner(options: &mut std::fs::OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
}

#[cfg(not(unix))]
fn restrict_to_owner(_options: &mut std::fs::OpenOptions) {}

// ---- TLS ----

/// The certificate and key of the public address.
#[derive(Clone)]
pub struct Tls {
    acceptor: TlsAcceptor,
    certificate: CertificateDer<'static>,
}

impl Tls {
    /// Reads a certificate chain, the server's own certificate first, and
    /// its private key, both PEM. Fails if they do not belong together.
    pub fn load(certificate: &Path, key: &Path) -> Result<Tls, String> {
        let chain = CertificateDer::pem_file_iter(certificate)
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(|error| format!("the TLS certificate could not be read: {error}"))?;
        let key = PrivateKeyDer::from_pem_file(key)
            .map_err(|error| format!("the TLS key could not be read: {error}"))?;
        let own = chain
            .first()
            .cloned()
            .ok_or("the TLS certificate file holds no certificate")?;
        webpki::EndEntityCert::try_from(&own)
            .map_err(|error| format!("the TLS certificate cannot be used: {error}"))?;
        let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(default_provider()))
            .with_protocol_versions(&[&TLS13])
            .and_then(|builder| builder.with_no_client_auth().with_single_cert(chain, key))
            .map_err(|error| format!("the TLS certificate and key cannot be used: {error}"))?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Tls {
            acceptor: TlsAcceptor::from(Arc::new(config)),
            certificate: own,
        })
    }

    /// Whether the certificate is for this DNS name or IP address.
    fn covers(&self, name: &str) -> bool {
        let Ok(name) = ServerName::try_from(name) else {
            return false;
        };
        webpki::EndEntityCert::try_from(&self.certificate)
            .is_ok_and(|certificate| certificate.verify_is_valid_for_subject_name(&name).is_ok())
    }
}

// ---- What an address serves, and to whom ----

/// How an address serves the RPC.
#[derive(Clone)]
pub enum Endpoint {
    /// Every method, to requests that carry the token: the local address.
    Local(Cookie),
    /// The read methods only: the public address, with TLS if given.
    Public(Option<Tls>),
}

impl Endpoint {
    fn access(&self) -> Access {
        match self {
            Endpoint::Local(_) => Access::Local,
            Endpoint::Public(_) => Access::Public,
        }
    }

    fn tls(&self) -> Option<&Tls> {
        match self {
            Endpoint::Local(_) => None,
            Endpoint::Public(tls) => tls.as_ref(),
        }
    }
}

/// The rule for `--rpc-bind`: a loopback address only.
pub fn check_local_address(address: SocketAddr) -> Result<(), String> {
    if address.ip().is_loopback() {
        return Ok(());
    }
    Err(format!(
        "--rpc-bind: {address} is not a loopback address. The full RPC never leaves this \
         machine; --rpc-public serves the read methods to others"
    ))
}

/// The rule for `--rpc-public`: TLS on any address that is not loopback.
pub fn check_public_address(address: SocketAddr, has_tls: bool) -> Result<(), String> {
    if address.ip().is_loopback() || has_tls {
        return Ok(());
    }
    Err(format!(
        "--rpc-public: {address} is not a loopback address, so it needs --rpc-public-cert and \
         --rpc-public-key. Or bind it to loopback, behind a reverse proxy that holds them"
    ))
}

/// Whether a host is a loopback name or address.
fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Decides which requests an address answers.
#[derive(Clone)]
struct Gate {
    endpoint: Endpoint,
    on_loopback: bool,
}

impl Gate {
    /// Why a request is refused, or nothing if it may go on.
    fn refusal<B>(&self, request: &Request<B>) -> Option<Response<HttpBody>> {
        if !self.host_is_served(request) {
            return Some(refuse(
                StatusCode::FORBIDDEN,
                "the Host header does not name this server\n",
            ));
        }
        if let Endpoint::Local(cookie) = &self.endpoint
            && !cookie.is_in(request.headers())
        {
            return Some(refuse(
                StatusCode::UNAUTHORIZED,
                "the token in the node's data directory is required\n",
            ));
        }
        None
    }

    /// Whether the request names a host this address serves. The host is in
    /// the Host header, in the request's target, or in both, and each one
    /// given must be right.
    fn host_is_served<B>(&self, request: &Request<B>) -> bool {
        let mut hosts = Vec::new();
        for value in request.headers().get_all(HOST) {
            let Ok(authority) = Authority::try_from(value.as_bytes()) else {
                return false;
            };
            hosts.push(authority);
        }
        hosts.extend(request.uri().authority().cloned());
        !hosts.is_empty() && hosts.iter().all(|host| self.serves(host))
    }

    fn serves(&self, authority: &Authority) -> bool {
        if authority.as_str().contains('@') {
            return false;
        }
        // An IPv6 address is in brackets here.
        let host = authority.host();
        let host = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host);
        (self.on_loopback && is_loopback_host(host))
            || self.endpoint.tls().is_some_and(|tls| tls.covers(host))
    }
}

fn refuse(status: StatusCode, reason: &'static str) -> Response<HttpBody> {
    let mut response = Response::new(HttpBody::from(reason));
    *response.status_mut() = status;
    response
}

// ---- The limit on WebSockets ----

/// The WebSockets open on a public address.
///
/// They are counted by IP address as bans are: an IPv6 address counts as its
/// /64 prefix, and loopback addresses are not counted apart, because behind a
/// reverse proxy every client comes from one.
#[derive(Clone, Default)]
struct WebSockets {
    open: Arc<Mutex<OpenWebSockets>>,
}

#[derive(Default)]
struct OpenWebSockets {
    total: usize,
    by_address: BTreeMap<BanTarget, usize>,
}

impl WebSockets {
    /// A place for one more WebSocket from `ip`, or nothing if a limit is
    /// reached. The place is free again when the slot is dropped.
    fn admit(&self, ip: IpAddr) -> Option<WebSocketSlot> {
        let address = BanTarget::address(ip);
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if open.total >= MAX_PUBLIC_WEBSOCKETS {
            return None;
        }
        if let Some(address) = &address {
            let count = open.by_address.entry(address.clone()).or_default();
            if *count >= MAX_PUBLIC_WEBSOCKETS_PER_IP {
                return None;
            }
            *count += 1;
        }
        open.total += 1;
        Some(WebSocketSlot {
            sockets: self.clone(),
            address,
        })
    }
}

/// One open WebSocket's place in [`WebSockets`].
struct WebSocketSlot {
    sockets: WebSockets,
    address: Option<BanTarget>,
}

impl Drop for WebSocketSlot {
    fn drop(&mut self) {
        let mut open = self
            .sockets
            .open
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        open.total -= 1;
        if let Some(address) = &self.address
            && let Some(count) = open.by_address.get_mut(address)
        {
            *count -= 1;
            if *count == 0 {
                open.by_address.remove(address);
            }
        }
    }
}

// ---- The server ----

/// Starts serving `endpoint`'s methods on `address`. Returns the address it
/// listens on, which tells the port when `address` asked for any. The server
/// stops when the handle is dropped.
pub async fn serve(
    address: SocketAddr,
    context: RpcContext,
    endpoint: Endpoint,
) -> io::Result<(SocketAddr, ServerHandle)> {
    match &endpoint {
        Endpoint::Local(_) => check_local_address(address),
        Endpoint::Public(tls) => check_public_address(address, tls.is_some()),
    }
    .map_err(|reason| io::Error::new(io::ErrorKind::InvalidInput, reason))?;

    let listener = TcpListener::bind(address).await?;
    let bound = listener.local_addr()?;
    let methods = Methods::from(module(context, endpoint.access()));
    let gate = Gate {
        endpoint,
        on_loopback: bound.ip().is_loopback(),
    };
    let (stop, handle) = stop_channel();
    tokio::spawn(accept_connections(listener, methods, gate, stop));
    Ok((bound, handle))
}

async fn accept_connections(listener: TcpListener, methods: Methods, gate: Gate, stop: StopHandle) {
    // The limit on WebSockets, on the public address only.
    let sockets = match gate.endpoint {
        Endpoint::Local(_) => None,
        Endpoint::Public(_) => Some(WebSockets::default()),
    };
    let connections = match sockets {
        None => MAX_REQUESTS_AT_ONCE,
        Some(_) => MAX_REQUESTS_AT_ONCE + MAX_PUBLIC_WEBSOCKETS as u32,
    };
    let config = ServerConfig::builder()
        .max_connections(connections)
        // Closes a WebSocket whose client is gone, which would otherwise
        // keep its place for good.
        .enable_ws_ping(PingConfig::new())
        .build();
    let builder = Server::builder().set_config(config).to_service_builder();
    loop {
        let (stream, client) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(error) => {
                    tracing::debug!("an RPC connection could not be accepted: {error}");
                    tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                    continue;
                }
            },
            () = stop.clone().shutdown() => return,
        };
        let _ = stream.set_nodelay(true);

        let rpc = builder.clone().build(methods.clone(), stop.clone());
        let checks = gate.clone();
        let sockets = sockets.clone();
        // Runs for each request of the connection.
        let service = tower::service_fn(move |request: Request<_>| {
            let mut refusal = checks.refusal(&request);
            let mut rpc = rpc.clone();
            if let (None, Some(sockets)) = (&refusal, &sockets)
                && ws::is_upgrade_request(&request)
            {
                match sockets.admit(client.ip()) {
                    Some(slot) => {
                        let closed = rpc.on_session_closed();
                        tokio::spawn(async move {
                            closed.await;
                            drop(slot);
                        });
                    }
                    None => {
                        refusal = Some(refuse(
                            StatusCode::TOO_MANY_REQUESTS,
                            "too many WebSockets are open\n",
                        ));
                    }
                }
            }
            async move {
                match refusal {
                    Some(response) => Ok(response),
                    None => rpc.call(request).await,
                }
            }
        });
        let stop = stop.clone();
        match gate.endpoint.tls().cloned() {
            None => {
                tokio::spawn(serve_with_graceful_shutdown(
                    stream,
                    service,
                    stop.shutdown(),
                ));
            }
            Some(tls) => {
                tokio::spawn(async move {
                    let handshake = tls.acceptor.accept(stream);
                    if let Ok(Ok(stream)) =
                        tokio::time::timeout(TLS_HANDSHAKE_TIMEOUT, handshake).await
                    {
                        tokio::spawn(serve_with_graceful_shutdown(
                            stream,
                            service,
                            stop.shutdown(),
                        ));
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_ip_address_holds_at_most_8_websockets() {
        let sockets = WebSockets::default();
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        let mut slots: Vec<_> = (0..MAX_PUBLIC_WEBSOCKETS_PER_IP)
            .map(|_| sockets.admit(ip("192.0.2.1")).unwrap())
            .collect();
        assert!(sockets.admit(ip("192.0.2.1")).is_none());
        assert!(sockets.admit(ip("::ffff:192.0.2.1")).is_none());
        assert!(sockets.admit(ip("192.0.2.2")).is_some());
        // One that closes makes room for one.
        slots.pop();
        slots.push(sockets.admit(ip("192.0.2.1")).unwrap());
        assert!(sockets.admit(ip("192.0.2.1")).is_none());

        // An IPv6 host has a whole /64 to itself.
        let _v6: Vec<_> = (0..MAX_PUBLIC_WEBSOCKETS_PER_IP)
            .map(|n| sockets.admit(ip(&format!("2001:db8::{n}"))).unwrap())
            .collect();
        assert!(sockets.admit(ip("2001:db8::ffff")).is_none());
        assert!(sockets.admit(ip("2001:db8:0:1::1")).is_some());

        drop(slots);
        drop(_v6);
        let open = sockets.open.lock().unwrap();
        assert_eq!(open.total, 0);
        assert!(open.by_address.is_empty());
    }
}
