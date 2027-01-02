use super::*;
use crate::controller_keys::worker_auth::https::sources::AddressRange;
/// RC-06 activity archive. It names no private key: the signing seed is an argument
/// of the host command that uses it.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityConfig {
    pub archive: PathBuf,
    pub checkpoints: PathBuf,
    pub public_key: PathBuf,
    pub public_key_sha256: String,
    /// RC-07 administrator allowlist beyond `primary` (the two directories above).
    /// The project Owner chooses among them; listing one moves nothing.
    #[serde(default)]
    pub targets: Vec<ActivityTarget>,
}
/// One more allowed storage target: a private directory for segments and one for
/// checkpoints. Local directories are not independent trust roots.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityTarget {
    pub id: String,
    pub archive: PathBuf,
    pub checkpoints: PathBuf,
}
/// More targets are not needed by any approved scenario.
const MAX_ACTIVITY_TARGETS: usize = 8;
/// ADR 0052: the only hosts that may connect to the browser listener, and whose
/// `X-Forwarded-*` headers are believed. They terminate the visitor's TLS.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReverseProxy {
    /// Exact addresses, as this host sees them. Ranges are not supported.
    pub trusted_addresses: Vec<std::net::IpAddr>,
}
const MAX_TRUSTED_ADDRESSES: usize = 4;
impl ReverseProxy {
    fn valid(&self) -> bool {
        let unique: std::collections::BTreeSet<_> = self.trusted_addresses.iter().collect();
        (1..=MAX_TRUSTED_ADDRESSES).contains(&self.trusted_addresses.len())
            && unique.len() == self.trusted_addresses.len()
            && self.trusted_addresses.iter().all(|a| {
                !a.is_unspecified()
                    && !a.is_multicast()
                    && *a != std::net::Ipv4Addr::BROADCAST
                    // An IPv4-mapped IPv6 address must be written as IPv4.
                    && a.to_canonical() == *a
            })
    }
}
/// ADR 0057: a second listener for workers alone, on its own port and with its own
/// certificate. Workers reach it directly, because their proof is bound to the TLS
/// connection that ends in this process.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerListenerConfig {
    pub listen: std::net::SocketAddr,
    /// The address that workers use, such as `https://[2001:db8::1]:8444`.
    pub origin: String,
    /// One self-signed certificate. Workers learn its digest with their one-use secret.
    pub certificate: PathBuf,
    pub tls_key: PathBuf,
    /// The worker networks. Connections from elsewhere are closed before TLS.
    pub allowed_networks: Vec<AddressRange>,
}
const MAX_WORKER_NETWORKS: usize = 4;
impl WorkerListenerConfig {
    fn valid(&self, panel: std::net::SocketAddr) -> bool {
        let Ok(origin) = url::Url::parse(&self.origin) else {
            return false;
        };
        origin.scheme() == "https"
            && origin.origin().ascii_serialization() == self.origin
            // Nothing in between may translate the port.
            && origin.port_or_known_default() == Some(self.listen.port())
            && self.listen.port() >= 1024
            && self.listen.port() != panel.port()
            && (1..=MAX_WORKER_NETWORKS).contains(&self.allowed_networks.len())
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeploymentConfig {
    pub version: u32,
    pub service_uid: u32,
    pub database: PathBuf,
    pub custody: PathBuf,
    pub scratch: PathBuf,
    pub assets: PathBuf,
    pub asset_sha256: String,
    pub backup_destination: PathBuf,
    pub backup_key: PathBuf,
    pub identity_verifier_key: PathBuf,
    pub identity_verifier_sha256: String,
    pub canonical_origin: String,
    pub listen: std::net::SocketAddr,
    pub certificate_chain: Vec<PathBuf>,
    pub tls_key: PathBuf,
    pub support_url: Option<String>,
    pub email: Option<super::super::human_auth::operational_mail::SmtpConfiguration>,
    /// Absent: no activity is archived, and none is hidden from the panel.
    #[serde(default)]
    pub activity: Option<ActivityConfig>,
    /// Absent: this controller has no GitHub client.
    #[serde(default)]
    pub github: Option<crate::controller_keys::github_app::GitHubAccess>,
    /// ADR 0059. Absent: this controller has no model account.
    #[serde(default)]
    pub model: Option<crate::controller_keys::provider_accounts::ModelAccess>,
    /// Absent: browsers connect directly and every forwarded header is refused.
    #[serde(default)]
    pub reverse_proxy: Option<ReverseProxy>,
    /// ADR 0057. Absent: no port is opened for workers.
    #[serde(default)]
    pub worker_listener: Option<WorkerListenerConfig>,
    /// ADR 0055. Absent: backups stay on this host only.
    #[serde(default)]
    pub offsite_backup: Option<OffsiteConfig>,
    /// RC-04 offline-validation marker. The field exists only in the offline
    /// build; the production parser rejects it as an unknown field.
    #[cfg(feature = "offline-validation")]
    #[serde(default)]
    pub offline_validation: bool,
    /// RC-09 loopback mail of an offline-validation run. Offline build only.
    #[cfg(feature = "offline-validation")]
    #[serde(default)]
    pub offline_email: Option<super::super::human_auth::operational_mail::OfflineMail>,
}
impl DeploymentConfig {
    /// Whether this is an RC-04 offline-validation configuration. Always
    /// `false` in a build without the feature, where the marker cannot parse.
    pub fn is_offline_validation(&self) -> bool {
        #[cfg(feature = "offline-validation")]
        {
            self.offline_validation
        }
        #[cfg(not(feature = "offline-validation"))]
        {
            false
        }
    }
    /// Configuration is host policy, never proof of human/provider/billing authority.
    pub fn validate(&self) -> Result<(), OperationError> {
        let invalid = OperationError::InvalidConfiguration;
        if self.version != 1
            || self.service_uid == 0
            || self.listen.port() < 1024
            || !(1..=8).contains(&self.certificate_chain.len())
            || !digest(&self.asset_sha256)
            || !digest(&self.identity_verifier_sha256)
        {
            return Err(invalid);
        }
        let origin = url::Url::parse(&self.canonical_origin).map_err(|_| invalid)?;
        if origin.scheme() != "https"
            || origin.host_str().is_none()
            || origin.path() != "/"
            || !origin.username().is_empty()
            || origin.password().is_some()
            || origin.query().is_some()
            || origin.fragment().is_some()
            || origin.origin().ascii_serialization() != self.canonical_origin
        {
            return Err(invalid);
        }
        if let Some(s) = &self.support_url {
            let u = url::Url::parse(s).map_err(|_| invalid)?;
            if s.len() > 512
                || u.scheme() != "https"
                || u.host_str().is_none()
                || !u.username().is_empty()
                || u.password().is_some()
            {
                return Err(invalid);
            }
        }
        #[cfg(feature = "offline-validation")]
        if self.offline_validation {
            // Offline runs are loopback-only and carry no production delivery
            // or support endpoints.
            let local = matches!(origin.host_str(), Some("localhost" | "127.0.0.1"));
            if !local
                || !self.listen.ip().is_loopback()
                || self.email.is_some()
                || self.support_url.is_some()
                || self.github.is_some()
                || self.model.is_some()
                || self.reverse_proxy.is_some()
                || self.offsite_backup.is_some()
                || self.worker_listener.is_some()
            {
                return Err(invalid);
            }
        }
        if self.reverse_proxy.as_ref().is_some_and(|p| !p.valid()) {
            return Err(invalid);
        }
        if self
            .worker_listener
            .as_ref()
            .is_some_and(|w| !w.valid(self.listen))
        {
            return Err(invalid);
        }
        if let Some(github) = &self.github {
            github.validate().map_err(|_| invalid)?;
        }
        if let Some(model) = &self.model {
            model.validate().map_err(|_| invalid)?;
        }
        if let Some(email) = &self.email {
            email.validate()?;
        }
        #[cfg(feature = "offline-validation")]
        if let Some(mail) = &self.offline_email {
            if !self.offline_validation {
                return Err(invalid);
            }
            mail.validate()?;
        }
        let dirs = self.protected_directories()?;
        let paths = dirs
            .iter()
            .copied()
            .chain(self.certificate_chain.iter().map(PathBuf::as_path))
            .chain([
                self.database.as_path(),
                self.tls_key.as_path(),
                self.identity_verifier_key.as_path(),
                self.backup_key.as_path(),
            ]);
        if paths.into_iter().any(|p| !normalized(p)) {
            return Err(invalid);
        }
        for (i, a) in dirs.iter().enumerate() {
            for b in &dirs[i + 1..] {
                if a.starts_with(b) || b.starts_with(a) {
                    return Err(invalid);
                }
            }
        }
        // Certificates/configuration may share a private config directory, never data or web roots.
        for p in self
            .certificate_chain
            .iter()
            .chain([&self.tls_key, &self.identity_verifier_key])
        {
            if dirs.iter().any(|d| p.starts_with(d)) {
                return Err(invalid);
            }
        }
        if let Some(a) = &self.activity {
            let mut ids = std::collections::BTreeSet::new();
            if a.targets.len() > MAX_ACTIVITY_TARGETS
                || a.targets.iter().any(|t| {
                    !crate::controller_keys::activity::valid_target_id(&t.id)
                        || t.id == crate::controller_keys::activity::PRIMARY
                        || !ids.insert(t.id.as_str())
                })
            {
                return Err(invalid);
            }
        }
        if let Some(a) = &self.activity
            && (!digest(&a.public_key_sha256)
                || !normalized(&a.public_key)
                || dirs.iter().any(|d| a.public_key.starts_with(d)))
        {
            return Err(invalid);
        }
        if let Some(email) = &self.email {
            for path in [&email.credential_file, &email.delivery_public_key] {
                if !normalized(path) || dirs.iter().any(|d| path.starts_with(d)) {
                    return Err(invalid);
                }
            }
        }
        if let Some(w) = &self.worker_listener {
            for path in [&w.certificate, &w.tls_key] {
                if !normalized(path) || dirs.iter().any(|d| path.starts_with(d)) {
                    return Err(invalid);
                }
            }
        }
        if let Some(offsite) = &self.offsite_backup {
            offsite.validate()?;
            if dirs.iter().any(|d| offsite.credential_file.starts_with(d)) {
                return Err(invalid);
            }
        }
        #[cfg(feature = "offline-validation")]
        if let Some(mail) = &self.offline_email {
            for path in [
                &mail.smtp.credential_file,
                &mail.smtp.delivery_public_key,
                &mail.ca_certificate,
            ] {
                if !normalized(path) || dirs.iter().any(|d| path.starts_with(d)) {
                    return Err(invalid);
                }
            }
        }
        Ok(())
    }
    /// Directories that must be separate from each other and from every key file.
    pub(super) fn protected_directories(&self) -> Result<Vec<&Path>, OperationError> {
        let invalid = OperationError::InvalidConfiguration;
        let mut dirs = vec![
            self.database.parent().ok_or(invalid)?,
            self.custody.as_path(),
            self.scratch.as_path(),
            self.assets.as_path(),
            self.backup_destination.as_path(),
            self.backup_key.parent().ok_or(invalid)?,
        ];
        if let Some(a) = &self.activity {
            dirs.extend([a.archive.as_path(), a.checkpoints.as_path()]);
            for t in &a.targets {
                dirs.extend([t.archive.as_path(), t.checkpoints.as_path()]);
            }
        }
        Ok(dirs)
    }
    pub fn load(path: &Path) -> Result<Self, OperationError> {
        let bytes = super::files::private_file(path, 16384)?;
        let config: Self =
            serde_json::from_slice(&bytes).map_err(|_| OperationError::InvalidConfiguration)?;
        config.validate()?;
        Ok(config)
    }
    pub(super) fn validate_host(&self) -> Result<(), OperationError> {
        self.validate()?;
        if rustix::process::geteuid().as_raw() != self.service_uid {
            return Err(OperationError::Unauthorized);
        }
        for p in [
            self.database
                .parent()
                .ok_or(OperationError::InvalidConfiguration)?,
            &self.custody,
            &self.scratch,
            &self.backup_destination,
            self.backup_key
                .parent()
                .ok_or(OperationError::InvalidConfiguration)?,
        ] {
            super::files::PrivateDirectory::open(p)?;
        }
        if let Some(a) = &self.activity {
            super::files::PrivateDirectory::open(&a.archive)?;
            super::files::PrivateDirectory::open(&a.checkpoints)?;
            for t in &a.targets {
                super::files::PrivateDirectory::open(&t.archive)?;
                super::files::PrivateDirectory::open(&t.checkpoints)?;
            }
        }
        super::files::public_directory(&self.assets)?;
        Ok(())
    }
}
pub(super) fn normalized(path: &Path) -> bool {
    path.is_absolute()
        && path != Path::new("/")
        && path.components().collect::<PathBuf>().as_os_str() == path.as_os_str()
        && path.components().all(|c| {
            matches!(
                c,
                std::path::Component::RootDir | std::path::Component::Normal(_)
            )
        })
}
pub(super) fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
