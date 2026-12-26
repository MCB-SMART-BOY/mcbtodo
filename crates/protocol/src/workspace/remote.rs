//! One TLS connection per native workspace exchange. TLS authenticates the
//! server before the first byte of the session is sent. The resident checks
//! the ticket and current grant graph when the operation leaves its queue.
use super::{Access, Command, ExchangeError, Id, ProtocolError, Reply, transact};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, StreamOwned,
    pki_types::{CertificateDer, ServerName, pem::PemObject},
};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(crate) struct Server {
    pub(super) address: SocketAddr,
    pub(super) issuer: [u8; 32],
    config: Arc<ClientConfig>,
}

impl Server {
    pub(crate) fn new(address: SocketAddr, pem: &str) -> Result<Self, ProtocolError> {
        if address.port() == 0 || address.ip().is_unspecified() || address.ip().is_multicast() {
            return Err(ProtocolError::Workspace(
                "expected a concrete TLS endpoint".into(),
            ));
        }
        let mut roots = RootCertStore::empty();
        let mut certs = CertificateDer::pem_slice_iter(pem.as_bytes());
        let invalid = || ProtocolError::Workspace("expected one PEM trust anchor".into());
        // The CA is copied into the private ticket. Reject mixed PEM files
        // (in particular a chain followed by a private key) and trailing text.
        let body = pem
            .trim()
            .strip_prefix("-----BEGIN CERTIFICATE-----")
            .and_then(|s| s.strip_suffix("-----END CERTIFICATE-----"))
            .ok_or_else(invalid)?;
        if body.contains("-----") {
            return Err(invalid());
        }
        let ca = certs.next().ok_or_else(invalid)?.map_err(|_| invalid())?;
        if certs.next().is_some() {
            return Err(invalid());
        }
        let issuer = Sha256::digest(ca.as_ref()).into();
        roots.add(ca).map_err(|_| invalid())?;
        let config = ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_root_certificates(roots)
        .with_no_client_auth();
        Ok(Self {
            address,
            issuer,
            config: Arc::new(config),
        })
    }

    pub(super) fn exchange(
        &self,
        identity: Option<(Id, Id)>,
        access: &Access,
        command: &Command,
        timeout: Duration,
    ) -> Result<Reply, ExchangeError> {
        use ExchangeError::NotSent;
        let target = access.target().ok_or_else(|| {
            NotSent(ProtocolError::Workspace(
                "TLS requires a session ticket".into(),
            ))
        })?;
        if identity.is_some_and(|id| id != target) {
            return Err(NotSent(ProtocolError::Workspace(
                "session root or epoch changed".into(),
            )));
        }
        let cancel = AtomicBool::new(false);
        let mut stream = self
            .connect(timeout, &cancel)
            .map_err(|e| NotSent(e.into()))?;
        transact(&mut stream, None, Some(target), access.clone(), command)
    }
    pub(crate) fn connect<'a>(
        &self,
        timeout: Duration,
        cancel: &'a AtomicBool,
    ) -> io::Result<StreamOwned<ClientConnection, DeadlineTcp<'a>>> {
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or(io::ErrorKind::InvalidInput)?;
        let socket = TcpStream::connect_timeout(&self.address, timeout)?;
        let mut socket = DeadlineTcp::new(socket, deadline, cancel);
        let mut tls = ClientConnection::new(
            self.config.clone(),
            ServerName::IpAddress(self.address.ip().into()),
        )
        .map_err(io::Error::other)?;
        tls.complete_io(&mut socket)?;
        Ok(StreamOwned::new(tls, socket))
    }
}

/// A single absolute deadline spans all TLS records, including the handshake.
/// Poll in short intervals so a daemon shutdown also interrupts idle peers.
pub struct DeadlineTcp<'a> {
    stream: TcpStream,
    deadline: Instant,
    cancel: &'a AtomicBool,
}
impl<'a> DeadlineTcp<'a> {
    pub fn new(stream: TcpStream, deadline: Instant, cancel: &'a AtomicBool) -> Self {
        Self {
            stream,
            deadline,
            cancel,
        }
    }
    pub fn set_deadline(&mut self, deadline: Instant) {
        self.deadline = deadline;
    }
    fn retry(
        &mut self,
        mut op: impl FnMut(&mut TcpStream, Duration) -> io::Result<usize>,
    ) -> io::Result<usize> {
        loop {
            if self.cancel.load(Ordering::Acquire) {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match op(&mut self.stream, left.min(Duration::from_millis(100))) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut
                            | io::ErrorKind::WouldBlock
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                result => return result,
            }
        }
    }
}
impl Read for DeadlineTcp<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.retry(|s, t| {
            s.set_read_timeout(Some(t))?;
            s.read(buf)
        })
    }
}
impl Write for DeadlineTcp<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.retry(|s, t| {
            s.set_write_timeout(Some(t))?;
            s.write(buf)
        })
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}
