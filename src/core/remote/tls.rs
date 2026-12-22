//! Encryption between two copies of Curio without an authority in between: a computer that shares makes its own certificate once, and those that paired with it know it by the certificate's fingerprint alone, not by name, date or address.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use base64::prelude::{Engine, BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use tokio_rustls::rustls::crypto::{ring, verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use tokio_rustls::rustls::{CertificateError, ClientConfig, DigitallySignedStruct, Error, RootCertStore, ServerConfig, SignatureScheme};
use tokio_rustls::TlsAcceptor;

use crate::core::system::net::Range;

/// The certificate and its key, in `sharing.json`; made when sharing is first turned on.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Identity {
    certificate: String,
    key: String,
}

impl Identity {
    pub(crate) fn new() -> Result<Identity, String> {
        let made = rcgen::generate_simple_self_signed(vec!["curio".to_string()]).map_err(|e| format!("Couldn't make a certificate: {e}"))?;
        Ok(Identity { certificate: BASE64_STANDARD.encode(made.cert.der()), key: BASE64_STANDARD.encode(made.signing_key.serialize_der()) })
    }

    pub(crate) fn fingerprint(&self) -> Option<String> {
        BASE64_STANDARD.decode(&self.certificate).ok().map(|der| fingerprint(&der))
    }

    fn acceptor(&self) -> Result<TlsAcceptor, String> {
        let part = |text: &str| BASE64_STANDARD.decode(text).map_err(|e| format!("This computer's certificate can't be read: {e}"));
        let (certificate, key) = (part(&self.certificate)?, part(&self.key)?);
        let config = ServerConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().map_err(|e| e.to_string())?;
        let config = config.with_no_client_auth().with_single_cert(vec![CertificateDer::from(certificate)], PrivatePkcs8KeyDer::from(key).into()).map_err(|e| format!("This computer's certificate can't be used: {e}"))?;
        Ok(TlsAcceptor::from(Arc::new(config)))
    }
}

/// What a certificate is known by, as a link carries it.
pub(crate) fn fingerprint(certificate: &[u8]) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(blake3::hash(certificate).as_bytes())
}

/// The beginning of a fingerprint for two people, or one at two screens, to compare: 64 bits, as `A1B2 C3D4 E5F6 0718`.
pub(crate) fn spoken(fingerprint: &str) -> String {
    let bytes = BASE64_URL_SAFE_NO_PAD.decode(fingerprint).unwrap_or_default();
    bytes.iter().take(8).collect::<Vec<_>>().chunks(2).map(|c| c.iter().map(|b| format!("{b:02X}")).collect::<String>()).collect::<Vec<_>>().join(" ")
}

fn provider() -> Arc<CryptoProvider> {
    static ONE: std::sync::LazyLock<Arc<CryptoProvider>> = std::sync::LazyLock::new(|| Arc::new(ring::default_provider()));
    ONE.clone()
}

// ---------------------------------------------------------------- answering

/// The first byte of a TLS connection; a plain request begins with a letter.
const HANDSHAKE: u8 = 0x16;
const HANDSHAKE_WAIT: Duration = Duration::from_secs(10);
/// Browsers open connections ahead and may leave them silent this long.
const SILENT: Duration = Duration::from_secs(120);

/// Who is at the other end.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Peer {
    pub(crate) address: SocketAddr,
    /// The connection is encrypted with this computer's own certificate.
    pub(crate) encrypted: bool,
    /// It passes on what others ask, so what it says of them counts: a program on this computer, or an address the person named (`Sharing::proxies`).
    pub(crate) proxy: bool,
}

pub(crate) trait Wire: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Wire for T {}

/// One port for browsers, which can't be told to trust this certificate, and for Curio itself: what a connection begins with says which it is.
pub(crate) struct Entrance {
    came: mpsc::Receiver<(Box<dyn Wire>, Peer)>,
    address: SocketAddr,
}

impl Entrance {
    /// Has to be called in the runtime that answers.
    pub(crate) fn new(listener: TcpListener, identity: Option<&Identity>, proxies: Vec<Range>) -> Result<Entrance, String> {
        let acceptor = identity.map(Identity::acceptor).transpose()?;
        let address = listener.local_addr().map_err(|e| e.to_string())?;
        let (tx, came) = mpsc::channel(64);
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, address)) => {
                        let proxy = address.ip().to_canonical().is_loopback() || proxies.iter().any(|r| r.holds(address.ip()));
                        tokio::spawn(admit(stream, Peer { address, encrypted: false, proxy }, acceptor.clone(), tx.clone()));
                    }
                    // out of handles or a connection already gone
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                }
                if tx.is_closed() {
                    return;
                }
            }
        });
        Ok(Entrance { came, address })
    }
}

/// Each connection finds out by itself what it is, so a silent one holds up no other.
async fn admit(stream: TcpStream, peer: Peer, acceptor: Option<TlsAcceptor>, tx: mpsc::Sender<(Box<dyn Wire>, Peer)>) {
    let _ = stream.set_nodelay(true);
    let mut first = [0u8; 1];
    let Ok(Ok(1)) = tokio::time::timeout(SILENT, stream.peek(&mut first)).await else { return };
    if first[0] != HANDSHAKE {
        let _ = tx.send((Box::new(stream), peer)).await;
        return;
    }
    let Some(acceptor) = acceptor else { return };
    if let Ok(Ok(tls)) = tokio::time::timeout(HANDSHAKE_WAIT, acceptor.accept(stream)).await {
        let _ = tx.send((Box::new(tls), Peer { encrypted: true, ..peer })).await;
    }
}

impl Listener for Entrance {
    type Io = Box<dyn Wire>;
    type Addr = Peer;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.came.recv().await {
            Some(c) => c,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<Peer> {
        Ok(Peer { address: self.address, encrypted: false, proxy: false })
    }
}

impl Connected<IncomingStream<'_, Entrance>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Entrance>) -> Peer {
        *stream.remote_addr()
    }
}

// ---------------------------------------------------------------- asking

/// Trusts one certificate, whatever it says about itself; without a fingerprint any, to find out which one is there before anything is sent.
#[derive(Debug)]
struct Known {
    fingerprint: Option<String>,
}

impl ServerCertVerifier for Known {
    fn verify_server_cert(&self, certificate: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, Error> {
        if self.fingerprint.as_ref().is_none_or(|f| *f == fingerprint(certificate)) {
            return Ok(ServerCertVerified::assertion());
        }
        Err(Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure))
    }

    fn verify_tls12_signature(&self, message: &[u8], certificate: &CertificateDer<'_>, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, certificate, signed, &provider().signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], certificate: &CertificateDer<'_>, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, certificate, signed, &provider().signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider().signature_verification_algorithms.supported_schemes()
    }
}

/// How to reach a computer by its own certificate.
pub(crate) fn knowing(fingerprint: Option<String>) -> Arc<ClientConfig> {
    let config = ClientConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().expect("the provider has every version");
    Arc::new(config.dangerous().with_custom_certificate_verifier(Arc::new(Known { fingerprint })).with_no_client_auth())
}

/// How to reach a proxy or VPN in front of one, whose certificate the usual authorities vouch for.
pub(crate) fn vouched() -> Arc<ClientConfig> {
    static ONE: std::sync::LazyLock<Arc<ClientConfig>> = std::sync::LazyLock::new(|| {
        let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let config = ClientConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().expect("the provider has every version");
        Arc::new(config.with_root_certificates(roots).with_no_client_auth())
    });
    ONE.clone()
}
