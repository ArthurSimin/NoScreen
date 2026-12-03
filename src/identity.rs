use std::{
    fs,
    io::{ErrorKind, Write},
    path::PathBuf,
    sync::Arc,
};

use anyhow::{Context, Result, anyhow, ensure};
use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
};
use sha2::{Digest, Sha256};

pub struct Identity {
    pub config: Arc<ServerConfig>,
    pub token: [u8; 16],
    pub fingerprint: [u8; 32],
}

pub fn settings_dir() -> Result<PathBuf> {
    #[cfg(windows)]
    let data = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .context("Cannot locate the NoScreen configuration directory")?;
    #[cfg(target_os = "linux")]
    let data = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .context("Cannot locate the NoScreen configuration directory")?;
    Ok(data.join("noscreen"))
}

pub fn random_token() -> Result<[u8; 16]> {
    let mut token = [0; 16];
    getrandom::fill(&mut token)
        .map_err(|error| anyhow!("Generate NoScreen credentials: {error}"))?;
    Ok(token)
}

impl Identity {
    pub fn load(persistent: bool) -> Result<Self> {
        if !persistent {
            return Self::parse(Self::generate()?);
        }
        let directory = settings_dir()?;
        let path = directory.join("host-identity-v1");
        match fs::read(&path) {
            Ok(bytes) => Self::parse(bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                fs::create_dir_all(&directory)?;
                let bytes = Self::generate()?;
                let mut temp = tempfile::NamedTempFile::new_in(directory)?;
                temp.write_all(&bytes)?;
                match temp.persist_noclobber(&path) {
                    Ok(_) => Self::parse(bytes),
                    Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
                        Self::parse(fs::read(path)?)
                    }
                    Err(error) => Err(error.error).context("Save the NoScreen pairing identity"),
                }
            }
            Err(error) => Err(error).context("Read the NoScreen pairing identity"),
        }
    }

    pub fn reset() -> Result<()> {
        match fs::remove_file(settings_dir()?.join("host-identity-v1")) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).context("Forget previously paired devices"),
        }
    }

    fn generate() -> Result<Vec<u8>> {
        let identity = rcgen::generate_simple_self_signed(vec!["noscreen.local".to_owned()])?;
        let mut bytes = random_token()?.to_vec();
        let cert = identity.cert.der();
        bytes.extend_from_slice(&u32::try_from(cert.len())?.to_be_bytes());
        bytes.extend_from_slice(cert);
        bytes.extend_from_slice(&identity.signing_key.serialize_der());
        Ok(bytes)
    }

    fn parse(bytes: Vec<u8>) -> Result<Self> {
        ensure!(
            bytes.len() > 20 && bytes.len() < 32_768,
            "Invalid NoScreen host identity"
        );
        let token = bytes[..16].try_into()?;
        let cert_length = u32::from_be_bytes(bytes[16..20].try_into()?) as usize;
        ensure!(
            cert_length > 0 && cert_length < bytes.len() - 20,
            "Invalid NoScreen certificate length"
        );
        let cert = CertificateDer::from(bytes[20..20 + cert_length].to_vec());
        let fingerprint = Sha256::digest(&cert).into();
        let key = PrivatePkcs8KeyDer::from(bytes[20 + cert_length..].to_vec()).into();
        let config = Arc::new(
            ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(vec![cert], key)?,
        );
        Ok(Self {
            config,
            token,
            fingerprint,
        })
    }
}
