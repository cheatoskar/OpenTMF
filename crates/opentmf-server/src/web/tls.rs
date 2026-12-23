//! TLS 1.3 for a page that is reached from outside.

use super::{Conn, Timed};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

pub struct Certificate(Arc<ServerConfig>);

pub struct Secure(StreamOwned<ServerConnection, Timed>);

impl Certificate {
    /// Two PEM files, as `openssl` and every certificate tool write them.
    pub fn load(certificate: &Path, key: &Path) -> Result<Certificate, String> {
        let fail = |p: &Path, e: String| format!("web: {}: {e}", p.display());
        let chain = CertificateDer::pem_file_iter(certificate)
            .and_then(|all| all.collect::<Result<Vec<_>, _>>())
            .map_err(|e| fail(certificate, e.to_string()))?;
        let secret = PrivateKeyDer::from_pem_file(key).map_err(|e| fail(key, e.to_string()))?;
        let config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .and_then(|b| b.with_no_client_auth().with_single_cert(chain, secret))
            .map_err(|e| fail(certificate, e.to_string()))?;
        Ok(Certificate(Arc::new(config)))
    }

    pub fn accept(&self, conn: Timed) -> Option<Secure> {
        Some(Secure(StreamOwned::new(ServerConnection::new(self.0.clone()).ok()?, conn)))
    }
}

impl Secure {
    pub fn close(mut self) {
        self.0.conn.send_close_notify();
        let _ = self.0.flush();
    }
}

impl Read for Secure {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for Secure {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl Conn for Secure {
    fn until(&mut self, t: Instant) {
        self.0.sock.until(t);
    }
}
