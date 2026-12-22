//! Connections to mail and chat servers, usually over TLS. A server's
//! certificate has to be vouched for by one of the web's authorities, or by
//! one this computer trusts (a company's own, say).

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::crypto::ring;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

const PATIENCE: Duration = Duration::from_secs(30);

pub trait Connection: AsyncRead + AsyncWrite + Send + Sync + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Sync + Unpin> Connection for T {}
pub type Boxed = Box<dyn Connection>;

/// A certificate of yours that a server knows you by, and its private key
pub struct Identity {
    certificates: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
}

impl Identity {
    /// Both in one PEM file
    pub fn read(file: &Path, shown: &str) -> Result<Self, String> {
        let pem = std::fs::read(file).map_err(|e| {
            let why = if e.kind() == io::ErrorKind::PermissionDenied { "permission denied".into() } else { e.to_string() };
            format!("Can't read the certificate {shown}: {why}")
        })?;
        Self::parse(&pem).ok_or(format!("{shown} needs both the certificate and the private key in it (cat cert.pem key.pem > nick.pem)"))
    }

    fn parse(pem: &[u8]) -> Option<Self> {
        let certificates: Vec<_> = CertificateDer::pem_slice_iter(pem).filter_map(Result::ok).collect();
        let key = PrivateKeyDer::from_pem_slice(pem).ok()?;
        (!certificates.is_empty()).then_some(Identity { certificates, key })
    }
}

pub async fn connect(host: &str, port: u16) -> Result<Boxed, String> {
    let tried = timeout(PATIENCE, TcpStream::connect((host, port))).await;
    let stream = tried.map_err(|_| io::ErrorKind::TimedOut.into()).and_then(|r| r).map_err(|e| unreachable(host, port, &e))?;
    let _ = stream.set_nodelay(true);
    Ok(Box::new(stream))
}

pub async fn secure(stream: Boxed, host: &str, identity: Option<&Identity>) -> Result<Boxed, String> {
    let mut trusted = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    trusted.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    // (the other provider, with post-quantum keys as well, takes a C compiler to build)
    #[allow(deprecated)]
    let provider = Arc::new(ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().map_err(|e| e.to_string())?.with_root_certificates(trusted);
    let config = match identity {
        Some(i) => config.with_client_auth_cert(i.certificates.clone(), i.key.clone_key()).map_err(|e| format!("That certificate can't be used: {e}"))?,
        None => config.with_no_client_auth(),
    };
    let name = ServerName::try_from(host.to_string()).map_err(|_| format!("{host} isn't a server's name"))?;
    let tried = timeout(PATIENCE, TlsConnector::from(Arc::new(config)).connect(name, stream)).await;
    match tried {
        Ok(Ok(stream)) => Ok(Box::new(stream)),
        Ok(Err(e)) => Err(format!("no secure connection to {host}: {e}")),
        Err(_) => Err(format!("no secure connection to {host}: it didn't answer")),
    }
}

fn unreachable(host: &str, port: u16, e: &io::Error) -> String {
    let why = match e.kind() {
        io::ErrorKind::TimedOut => format!("it timed out. Is the network up, or is port {port} blocked (some networks only allow web traffic)?"),
        io::ErrorKind::ConnectionRefused => "it refused the connection".into(),
        _ => e.to_string(),
    };
    format!("couldn't reach {host}:{port}: {why}")
}

/// This computer: where a connection nobody else can listen to doesn't need TLS
pub fn is_local(host: &str) -> bool {
    host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn says_what_went_wrong() {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert_eq!(connect("127.0.0.1", free).await.err().unwrap(), format!("couldn't reach 127.0.0.1:{free}: it refused the connection"));
        assert!(Identity::parse(b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n").is_none(), "no key");
        assert!(is_local("127.0.0.1") && is_local("::1") && !is_local("example.org"));
    }

    #[tokio::test]
    async fn an_unknown_certificate_is_refused() {
        // something that answers, but not with TLS
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let _ = tokio::io::AsyncWriteExt::write_all(&mut s, b"* OK hello\r\n").await;
        });
        let s = connect("127.0.0.1", port).await.unwrap();
        assert!(secure(s, "localhost", None).await.err().unwrap().starts_with("no secure connection to localhost: "));
    }
}
