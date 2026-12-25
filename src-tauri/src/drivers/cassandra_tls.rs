//! Checking a Cassandra node's certificate.
//!
//! The driver asks for the certificate to name the node's IP address, which few
//! do. One that names a contact point as typed is taken too.

use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, Error, SignatureScheme};
use rustls_platform_verifier::Verifier;

use super::{DbError, Result};

#[derive(Debug)]
struct NamedByContact {
    /// The system's trusted authorities.
    inner: Arc<dyn ServerCertVerifier>,
    contacts: Vec<ServerName<'static>>,
    /// Whether the node's address may be what the certificate names. Through a
    /// tunnel it is this computer's, which says nothing about the server.
    by_address: bool,
}

impl ServerCertVerifier for NamedByContact {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, Error> {
        let address = self.by_address.then_some(server_name);
        let mut refusal = None;
        for name in address.into_iter().chain(&self.contacts) {
            match self
                .inner
                .verify_server_cert(end_entity, intermediates, name, ocsp_response, now)
            {
                Ok(verified) => return Ok(verified),
                Err(error) => {
                    refusal.get_or_insert(error);
                }
            }
        }
        Err(refusal.unwrap_or(Error::General("no server name to check".into())))
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

pub(super) fn config(contacts: &[String], tunneled: bool) -> Result<Arc<ClientConfig>> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let inner = Verifier::new(provider.clone()).map_err(DbError::other)?;
    let verifier = NamedByContact {
        inner: Arc::new(inner),
        contacts: contacts
            .iter()
            .filter_map(|host| ServerName::try_from(host.clone()).ok())
            .collect(),
        by_address: !tunneled,
    };
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(DbError::other)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    Ok(Arc::new(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trusts a certificate only for one name.
    #[derive(Debug)]
    struct Only {
        name: &'static str,
    }

    impl ServerCertVerifier for Only {
        fn verify_server_cert(
            &self,
            _: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            name: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> std::result::Result<ServerCertVerified, Error> {
            if *name == ServerName::try_from(self.name).unwrap() {
                Ok(ServerCertVerified::assertion())
            } else {
                Err(Error::General("wrong name".into()))
            }
        }

        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &DigitallySignedStruct,
        ) -> std::result::Result<HandshakeSignatureValid, Error> {
            Ok(HandshakeSignatureValid::assertion())
        }

        fn verify_tls13_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &DigitallySignedStruct,
        ) -> std::result::Result<HandshakeSignatureValid, Error> {
            Ok(HandshakeSignatureValid::assertion())
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            Vec::new()
        }
    }

    /// Whether a certificate for `certified` is taken from the node at 10.0.0.7
    /// of a cluster typed as `db.local`.
    fn accepts(certified: &'static str, tunneled: bool) -> bool {
        let verifier = NamedByContact {
            inner: Arc::new(Only { name: certified }),
            contacts: vec![ServerName::try_from("db.local").unwrap()],
            by_address: !tunneled,
        };
        let certificate = CertificateDer::from(Vec::new());
        let address = ServerName::try_from("10.0.0.7").unwrap();
        verifier
            .verify_server_cert(&certificate, &[], &address, &[], UnixTime::now())
            .is_ok()
    }

    #[test]
    fn takes_a_certificate_that_names_a_contact_point() {
        // Act
        let accepted = accepts("db.local", false);

        // Assert
        assert!(accepted);
    }

    #[test]
    fn refuses_a_certificate_that_names_neither_node_nor_contact_point() {
        // Act
        let accepted = accepts("evil.example", false);

        // Assert
        assert!(!accepted);
    }

    #[test]
    fn ignores_the_local_address_of_a_tunneled_node() {
        // Act
        let accepted = accepts("10.0.0.7", true);

        // Assert
        assert!(!accepted);
    }
}
