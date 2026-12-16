// Jackson Coxson
// Inspired by pymobiledevice3

use std::str::FromStr;

use rsa::sha2::Sha256;
use rsa::{
    PrivateKey, PublicKey,
    pkcs1::DecodeRsaPublicKey,
    pkcs1v15::SigningKey,
    pkcs8::{EncodePrivateKey, LineEnding, SubjectPublicKeyInfo},
};
use x509_cert::{
    Certificate,
    builder::{Builder, CertificateBuilder, profile::BuilderProfile},
    der::{EncodePem, asn1::GeneralizedTime},
    name::Name,
    serial_number::SerialNumber,
    time::{Time, Validity},
};

#[derive(Clone, Debug)]
pub struct CaReturn {
    pub host_cert: Vec<u8>,
    pub dev_cert: Vec<u8>,
    pub private_key: Vec<u8>,
}

// Apple's local pairing uses an empty host DN and a device CN. These
// are not web PKI identities. Keep the original pairing profile and DER
// extension order when using the RustCrypto 0.3 certificate builder.
struct PairingProfile(Name);
impl BuilderProfile for PairingProfile {
    fn get_issuer(&self, subject: &Name) -> Name {
        subject.clone()
    }
    fn get_subject(&self) -> Name {
        self.0.clone()
    }
    fn build_extensions(
        &self,
        key: x509_cert::spki::SubjectPublicKeyInfoRef<'_>,
        _: x509_cert::spki::SubjectPublicKeyInfoRef<'_>,
        _: &x509_cert::TbsCertificate,
    ) -> x509_cert::builder::Result<Vec<x509_cert::ext::Extension>> {
        use x509_cert::ext::{
            ToExtension,
            pkix::{BasicConstraints, KeyUsage, KeyUsages, SubjectKeyIdentifier},
        };
        let mut parts = vec![SubjectKeyIdentifier::try_from(key)?.to_extension(&self.0, &[])?];
        parts.push(
            BasicConstraints {
                ca: true,
                path_len_constraint: None,
            }
            .to_extension(&self.0, &parts)?,
        );
        parts.push(
            KeyUsage(KeyUsages::KeyCertSign | KeyUsages::CRLSign).to_extension(&self.0, &parts)?,
        );
        Ok(parts)
    }
}

pub fn make_cert(
    signing_key: &PrivateKey,
    public_key: &PublicKey,
    common_name: Option<&str>,
) -> Result<Certificate, Box<dyn std::error::Error>> {
    // Create subject/issuer name
    let name = match common_name {
        Some(name) => Name::from_str(&format!("CN={name}"))?,
        None => Name::default(),
    };

    // Set validity (10 years). We avoid `Validity::from_now` because it
    // calls `std::time::SystemTime::now()`, which panics at runtime on
    // wasm32-unknown-unknown. `web-time` is a zero-cost alias on native
    // and uses `Date.now()` on wasm.
    let lifetime = std::time::Duration::from_secs(
        365 * 9 * 24 * 60 * 60, // idk like 9 years
    );
    let now_unix = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_err(|e| format!("system time before unix epoch: {e}"))?;
    let then_unix = now_unix + lifetime;
    let validity = Validity::new(
        Time::GeneralTime(GeneralizedTime::from_unix_duration(now_unix)?),
        Time::GeneralTime(GeneralizedTime::from_unix_duration(then_unix)?),
    );

    let signing_key = SigningKey::<Sha256>::new(signing_key.clone());
    let public_key = SubjectPublicKeyInfo::from_key(public_key)?;

    // Build certificate
    let cert = CertificateBuilder::new(
        PairingProfile(name),
        SerialNumber::new(&[1])?,
        validity,
        public_key,
    )?;

    // Sign the certificate
    let tbs_cert = cert.build(&signing_key)?;

    Ok(tbs_cert)
}

// Equivalent to dump_cert
fn dump_cert(cert: &Certificate) -> Result<String, Box<dyn std::error::Error>> {
    let b = cert.to_pem(LineEnding::LF)?;
    Ok(b)
}

pub(crate) fn generate_certificates(
    device_public_key_pem: &[u8],
    private_key: Option<PrivateKey>,
) -> Result<CaReturn, Box<dyn std::error::Error>> {
    // Load device public key
    let device_public_key = PublicKey::from_pkcs1_pem(std::str::from_utf8(device_public_key_pem)?)?;

    // Generate or use provided private key
    let private_key = match private_key {
        Some(p) => p,
        None => {
            let mut rng = rand::rngs::SysRng;
            PrivateKey::new(&mut rng, 2048)?
        }
    };

    // Create CA cert
    let ca_public_key = PublicKey::from(&private_key);
    let ca_cert = make_cert(&private_key, &ca_public_key, None)?;

    // Create device cert
    let dev_cert = make_cert(&private_key, &device_public_key, Some("Device"))?;

    Ok(CaReturn {
        host_cert: dump_cert(&ca_cert)?.into_bytes(),
        dev_cert: dump_cert(&dev_cert)?.into_bytes(),
        private_key: private_key
            .to_pkcs8_pem(LineEnding::LF)?
            .as_bytes()
            .to_vec(),
    })
}
