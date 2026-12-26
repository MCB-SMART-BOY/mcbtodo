//! Optional TLS listener for the pinned workspace. Client identity always
//! comes from a session ticket, including connections over loopback.
use super::{Caller, Command, Failure, Reply, TRANSFER, respond};
use anyhow::{Context, Result, anyhow};
use mcbtodo_domain::Id;
use mcbtodo_platform::private_file::read_private_file;
use mcbtodo_protocol::workspace::{DeadlineTcp, read_remote_authorized};
use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    crypto::aws_lc_rs,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use std::{
    io::Write,
    net::{TcpListener, TcpStream},
    sync::{Arc, atomic::AtomicBool},
    time::Instant,
};

pub(super) struct Listener {
    pub(super) socket: TcpListener,
    config: Arc<ServerConfig>,
}

impl Listener {
    pub(super) fn bind(options: &crate::Serve) -> Result<Option<Self>> {
        let Some(address) = options.listen else {
            return Ok(None);
        };
        let chain = options.tls_cert.as_deref().context("missing --tls-cert")?;
        let key = options.tls_key.as_deref().context("missing --tls-key")?;
        // PEM diagnostics can include bytes from the original input.
        let certs = CertificateDer::pem_file_iter(chain)
            .map_err(|_| anyhow!("cannot open TLS certificate chain"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| anyhow!("invalid TLS certificate chain"))?;
        let key = PrivateKeyDer::from_pem_reader(read_private_file(key)?)
            .map_err(|_| anyhow!("invalid TLS private key"))?;
        let config = ServerConfig::builder_with_provider(aws_lc_rs::default_provider().into())
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .map_err(|_| anyhow!("invalid or mismatched TLS certificate and key"))?;
        let socket = TcpListener::bind(address)
            .with_context(|| format!("binding TLS workspace listener at {address}"))?;
        Ok(Some(Self {
            socket,
            config: Arc::new(config),
        }))
    }

    pub(super) fn exchange(
        &self,
        socket: TcpStream,
        identity: (Id, Id),
        dispatch: &impl Fn(Caller, Command) -> Result<Result<Reply, Failure>>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        // Cover TLS handshaking and the entire request with one deadline.
        let socket = DeadlineTcp::new(socket, Instant::now() + TRANSFER, cancel);
        let conn = ServerConnection::new(Arc::clone(&self.config))?;
        let mut stream = StreamOwned::new(conn, socket);
        let request = read_remote_authorized(&mut stream, identity);
        respond(
            &mut stream,
            request,
            dispatch,
            |tls, expires| tls.sock.set_deadline(expires),
            Failure::redacted,
        )?;
        if !stream.conn.is_handshaking() {
            stream.conn.send_close_notify();
            let _ = stream.flush();
        }
        Ok(())
    }
}

#[cfg(test)]
impl Listener {
    // Disconnect and shutdown tests stop before a certificate is selected.
    pub(super) fn for_handshake_tests() -> Result<Self> {
        let config = ServerConfig::builder_with_provider(aws_lc_rs::default_provider().into())
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(rustls::server::ResolvesServerCertUsingSni::new()));
        Ok(Self {
            socket: TcpListener::bind("127.0.0.1:0")?,
            config: Arc::new(config),
        })
    }
}

#[test]
fn disconnect_during_handshake_never_dispatches_or_stops_the_service() -> Result<()> {
    let listener = Listener::for_handshake_tests()?;
    let cancel = AtomicBool::new(false);
    for _ in 0..2 {
        drop(TcpStream::connect(listener.socket.local_addr()?)?);
        listener.exchange(
            listener.socket.accept()?.0,
            (Id::new_v4(), Id::new_v4()),
            &|_, _| panic!("incomplete TLS handshake reached the owner"),
            &cancel,
        )?;
    }
    Ok(())
}

#[test]
fn malformed_private_key_never_reaches_diagnostics() -> Result<()> {
    let chain = tempfile::NamedTempFile::new()?;
    let mut key = tempfile::NamedTempFile::new()?;
    writeln!(key, "-----BEGIN PRIVATE KEY-----private-test-marker")?;
    let options = crate::Serve {
        listen: Some("127.0.0.1:0".parse()?),
        tls_cert: Some(chain.path().into()),
        tls_key: Some(key.path().into()),
        ..Default::default()
    };
    let Err(error) = Listener::bind(&options) else {
        panic!("malformed key was accepted");
    };
    assert_eq!(format!("{error:#}"), "invalid TLS private key");
    Ok(())
}
