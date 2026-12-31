use anyhow::{bail, ensure, Context, Result};
use base::message_proto as rd;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use hbb_common::{
    config::compute_permanent_password_h1 as h1,
    protobuf::Message,
    rendezvous_proto::IdPk,
    sodiumoxide::{
        crypto::{box_, secretbox, sign},
        utils::memcmp,
    },
    tcp::{self, FramedStream as Wire, KxTranscript},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const V1: &[u8] = b"nekotunnel/1+yamux";
const EXT: u32 = 31001;
#[cfg(test)]
#[path = "identity_tests.rs"]
pub(crate) mod tests;

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Allowlist {
    pub enabled: bool,
    pub ids: BTreeMap<String, Option<String>>,
}
impl Allowlist {
    // Classic LoginRequest carries a claimed ID, never a proven controller key.
    pub fn permits(&self, id: &str, verified_key: Option<&str>) -> bool {
        !self.enabled
            || match self.ids.get(id) {
                Some(None) => true,
                Some(Some(pin)) => Some(pin.as_str()) == verified_key,
                None => false,
            }
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub id: String,
    pub server: String,
    pub relay: String,
    #[serde(flatten)]
    pub(crate) relay_options: crate::relay::Options,
    #[serde(default)]
    pub api_server: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ip_family: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub protocol: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub wss: String,
    pub key: String,
    pub uuid: String,
    secret: String,
    salt: String,
    verifier: String,
    #[serde(default)]
    totp: Option<String>,
    pub services: BTreeMap<String, String>,
    pub grants: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub allowlist: Allowlist,
    #[serde(default)]
    pub legacy_files: Option<PathBuf>,
    #[serde(default)]
    pub legacy_terminal: bool,
    #[serde(default)]
    pub legacy_port_forward: bool,
    #[serde(default)]
    pub auth_mode: crate::approval::AuthMode,
}

pub fn password() -> Result<String> {
    if let Ok(p) = std::env::var("NEKO_PASSWORD") {
        return Ok(p);
    }
    let mut s = String::new();
    std::io::stdin().read_line(&mut s)?;
    ensure!(!s.trim_end().is_empty(), "supply the password on stdin");
    Ok(s.trim_end_matches(['\r', '\n']).to_owned())
}
fn sk(c: &Config) -> Result<sign::SecretKey> {
    sign::SecretKey::from_slice(&B64.decode(&c.secret)?).context("invalid secret key")
}
pub fn create(
    path: &Path,
    server: String,
    relay: String,
    api_server: Option<String>,
    key: String,
    host: bool,
) -> Result<()> {
    create_with_network(
        path,
        server,
        relay,
        api_server,
        key,
        host,
        Default::default(),
    )
}
pub(crate) fn create_with_network(
    path: &Path,
    server: String,
    relay: String,
    api_server: Option<String>,
    key: String,
    host: bool,
    (ip_family, protocol, wss, relay_options): (String, String, String, crate::relay::Options),
) -> Result<()> {
    let (_, secret) = sign::gen_keypair();
    let salt = uuid::Uuid::new_v4().simple().to_string();
    let verifier = if host {
        let p = password()?;
        ensure!(p.len() >= 12, "use at least 12 characters");
        B64.encode(h1(&p, &salt))
    } else {
        String::new()
    };
    let c = Config {
        id: (1000000000 + hbb_common::rand::random::<u32>() % 1000000000).to_string(),
        server,
        relay,
        relay_options,
        api_server,
        ip_family,
        protocol,
        wss,
        key,
        uuid: uuid::Uuid::new_v4().to_string(),
        secret: B64.encode(secret.0),
        salt,
        verifier,
        totp: None,
        services: BTreeMap::new(),
        grants: BTreeMap::new(),
        allowlist: Allowlist::default(),
        legacy_files: None,
        legacy_terminal: false,
        legacy_port_forward: false,
        auth_mode: Default::default(),
    };
    c.validate()?;
    let mut opts = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.write(true).create_new(true).open(path)?;
    serde_json::to_writer_pretty(&mut f, &c)?;
    f.sync_all()?;
    c.show()
}
impl Config {
    pub fn load(p: &Path) -> Result<Self> {
        let file = fs::File::open(p)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(
                file.metadata()?.mode() & 0o077 == 0,
                "config must be private (chmod 600)"
            );
        }
        let c: Self = serde_json::from_reader(file)?;
        c.validate()?;
        Ok(c)
    }
    fn validate(&self) -> Result<()> {
        crate::server_config::validate_network(&self.ip_family, &self.protocol, &self.wss)?;
        self.relay_options.validate()?;
        ensure!(
            self.id.len() >= 6 && self.id.bytes().all(|b| b.is_ascii_digit()),
            "invalid ID"
        );
        let _ = sk(self)?;
        let _ = self.root()?;
        ensure!(
            !self.server.is_empty() && !self.relay.is_empty(),
            "set server and relay"
        );
        ensure!(
            self.verifier.is_empty() || B64.decode(&self.verifier)?.len() == 32,
            "bad verifier"
        );
        ensure!(
            cfg!(target_os = "linux")
                || (!self.legacy_terminal
                    && !self.legacy_port_forward
                    && self.legacy_files.is_none()),
            "legacy services require Linux"
        );
        if let Some(path) = &self.legacy_files {
            ensure!(
                path.is_absolute() && path.is_dir() && path.parent().is_some(),
                "choose a dedicated legacy share directory"
            );
        }
        for (name, path) in &self.services {
            ensure!(
                valid_service(name) && name != crate::approval::ADMIN_SERVICE,
                "invalid or reserved service name"
            );
            if path == "builtin:echo" {
                continue;
            }
            let endpoint = path.strip_prefix("scoped:").unwrap_or(path);
            #[cfg(unix)]
            ensure!(
                Path::new(endpoint).is_absolute(),
                "use an absolute Unix socket path"
            );
            #[cfg(windows)]
            ensure!(
                endpoint.starts_with(r"\\.\pipe\neko-"),
                "only local neko- pipes are supported"
            );
        }
        ensure!(
            !self.allowlist.enabled || !self.allowlist.ids.is_empty(),
            "add an ID before enabling, or disable before removing the last ID"
        );
        for (id, pin) in &self.allowlist.ids {
            ensure!(
                (6..=64).contains(&id.len())
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
                "invalid controller ID"
            );
            if let Some(key) = pin {
                ensure!(
                    B64.decode(key)?.len() == 32,
                    "invalid controller public key"
                )
            }
        }
        for (key, names) in &self.grants {
            if key != "*" {
                ensure!(
                    B64.decode(key)?.len() == 32,
                    "expected a controller public key or *"
                );
            }
            ensure!(
                (key != "*" || !names.is_empty())
                    && names.iter().all(|name| self.services.contains_key(name)),
                "grant names must reference registered services"
            );
        }
        if let Some(secret) = &self.totp {
            use totp_rs::{Algorithm, Secret, TOTP};
            TOTP::new(
                Algorithm::SHA1,
                6,
                1,
                30,
                Secret::Encoded(secret.clone()).to_bytes()?,
            )?;
        }
        Ok(())
    }
    /// Only provision an application-owned identity. Preserve existing grants and policy.
    pub fn prepare_harness(path: &Path, server: &str, endpoint: &str) -> Result<Self> {
        ensure!(!path.exists(), "profile already exists");
        let tmp = path.with_extension(format!("{}.init", uuid::Uuid::new_v4()));
        let result = (|| {
            Self::ensure_client_identity(&tmp)?;
            let mut c = Self::load(&tmp)?;
            c.import_server(server)?;
            c.verifier = B64.encode(h1(&uuid::Uuid::new_v4().to_string(), &c.salt));
            c.services
                .insert("harness".into(), format!("scoped:{endpoint}"));
            c.grants.insert("*".into(), vec!["harness".into()]);
            c.validate()?;
            c.store(&tmp)?;
            fs::hard_link(&tmp, path)?;
            Ok(c)
        })();
        let _ = fs::remove_file(tmp);
        result
    }

    pub fn set_password(&mut self, pass: &str) -> Result<()> {
        ensure!(self.can_serve(), "expected a host config");
        ensure!(pass.len() >= 12, "use at least 12 characters");
        self.salt = uuid::Uuid::new_v4().simple().to_string();
        self.verifier = B64.encode(h1(pass, &self.salt));
        Ok(())
    }
    pub(crate) fn set_legacy(
        &mut self,
        files: Option<PathBuf>,
        terminal: bool,
        port_forward: bool,
    ) -> Result<()> {
        ensure!(cfg!(target_os = "linux"), "legacy services require Linux");
        if files.is_some() || terminal || port_forward {
            ensure!(
                self.totp.is_none() && self.auth_mode != crate::approval::AuthMode::Approve,
                "legacy services require password authentication without TOTP"
            );
            ensure!(
                !self.allowlist.enabled || self.allowlist.ids.values().any(Option::is_none),
                "classic clients cannot satisfy a pinned device key"
            );
        }
        if let Some(path) = &files {
            ensure!(path.is_absolute(), "choose an absolute share directory");
        }
        self.legacy_files = files.map(fs::canonicalize).transpose()?;
        self.legacy_terminal = terminal;
        self.legacy_port_forward = port_forward;
        Ok(())
    }
    pub fn store(&self, path: &Path) -> Result<()> {
        self.validate()?;
        atomic_json(path, self)
    }
}
pub(crate) fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut opts = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.write(true).create_new(true).open(&tmp)?;
    let result = (|| -> Result<()> {
        serde_json::to_writer_pretty(&mut f, value)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
impl Config {
    pub fn root(&self) -> Result<sign::PublicKey> {
        sign::PublicKey::from_slice(&B64.decode(&self.key)?).context("bad hbbs key")
    }
    pub fn pk(&self) -> Result<sign::PublicKey> {
        Ok(sk(self)?.public_key())
    }
    pub fn show(&self) -> Result<()> {
        println!(
            "{}",
            serde_json::json!({"id":self.id,"public":B64.encode(self.pk()?.0)})
        );
        Ok(())
    }
    pub fn same_registration(&self, next: &Self) -> bool {
        self.id == next.id
            && self.uuid == next.uuid
            && self.secret == next.secret
            && self.server == next.server
            && self.relay == next.relay
            && self.relay_options == next.relay_options
            && self.api_server == next.api_server
            && self.ip_family == next.ip_family
            && self.protocol == next.protocol
            && self.wss == next.wss
            && self.key == next.key
    }
    pub fn can_serve(&self) -> bool {
        !self.verifier.is_empty()
    }
    pub fn ensure_client_identity(path: &Path) -> Result<(String, String)> {
        // The settings page and the connection isolate can both run on first use.
        static INIT: Mutex<()> = Mutex::new(());
        let _guard = INIT
            .lock()
            .map_err(|_| anyhow::anyhow!("identity lock unavailable"))?;
        if path.try_exists()? {
            let c = Self::load(path)?;
            return Ok((c.id.clone(), B64.encode(c.pk()?.0)));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let (_, secret) = sign::gen_keypair();
        let c = Config {
            id: (1000000000 + hbb_common::rand::random::<u32>() % 1000000000).to_string(),
            server: "default".into(),
            relay: "default".into(),
            relay_options: Default::default(),
            api_server: Some(String::new()),
            ip_family: String::new(),
            protocol: String::new(),
            wss: String::new(),
            key: B64.encode([0u8; 32]),
            uuid: uuid::Uuid::new_v4().to_string(),
            secret: B64.encode(secret.0),
            salt: uuid::Uuid::new_v4().simple().to_string(),
            verifier: String::new(),
            totp: None,
            services: BTreeMap::new(),
            grants: BTreeMap::new(),
            allowlist: Allowlist::default(),
            legacy_files: None,
            legacy_terminal: false,
            legacy_port_forward: false,
            auth_mode: Default::default(),
        };
        c.store(path)?;
        Ok((c.id.clone(), B64.encode(c.pk()?.0)))
    }
    fn granted(&self, key: &str) -> &[String] {
        self.grants
            .get(key)
            .or_else(|| self.grants.get("*"))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    pub fn allowed(&self, key: &str, name: &str) -> bool {
        self.services.contains_key(name) && self.granted(key).iter().any(|s| s == name)
    }
}
pub fn valid_service(name: &str) -> bool {
    (1..=96).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

#[derive(Debug)]
pub struct PasswordRejected;
impl std::fmt::Display for PasswordRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("tunnel password rejected")
    }
}
impl std::error::Error for PasswordRejected {}

pub async fn packet(w: &mut Wire) -> Result<Vec<u8>> {
    loop {
        let b = w.next().await.context("peer closed")??;
        if b.is_empty() {
            continue;
        }
        ensure!(b.len() > 1, "truncated packet");
        return Ok(b.to_vec());
    }
}
fn capability(m: &impl Message) -> bool {
    matches!(m.special_fields().unknown_fields().get(EXT), Some(hbb_common::protobuf::UnknownValueRef::LengthDelimited(v)) if v==V1)
}
fn mark(m: &mut impl Message) {
    m.mut_special_fields()
        .mut_unknown_fields()
        .add_length_delimited(EXT, V1.to_vec());
}
fn identify(data: &[u8], key: &sign::PublicKey, id: &str) -> Result<IdPk> {
    let raw = sign::verify(data, key).map_err(|_| anyhow::anyhow!("invalid signed identity"))?;
    let msg = IdPk::parse_from_bytes(&raw)?;
    ensure!(msg.id == id && msg.pk.len() == 32, "wrong identity");
    Ok(msg)
}

/// The Host key signed by the configured ID server. Check a saved invitation
/// against this identity before sending the controller's login or password.
pub(crate) fn host_public(c: &Config, cert: &[u8], id: &str) -> Result<String> {
    Ok(B64.encode(identify(cert, &c.root()?, id)?.pk))
}

fn proof(h: &[u8], challenge: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(h)
        .chain_update(challenge.as_bytes())
        .finalize()
        .into()
}
#[derive(Serialize, Deserialize)]
struct Auth {
    // Additional proof lets older v1 hosts keep verifying the original transcript.
    #[serde(default)]
    id: String,
    #[serde(default)]
    id_signature: String,
    key: String,
    signature: String,
    response: String,
    otp: Option<String>,
    #[serde(default)]
    baseline: bool,
    #[serde(default)]
    manual_approve: bool,
}
// The client's long-term key signs the live exchange, not a reusable ID.
fn binding(host: &[u8], client: &[u8], challenge: &str) -> Vec<u8> {
    [V1, host, client, challenge.as_bytes()].concat()
}
fn id_binding(transcript: &[u8], id: &str) -> Vec<u8> {
    [
        b"nekotunnel/controller-id/v1\0".as_slice(),
        transcript,
        id.as_bytes(),
    ]
    .concat()
}
pub async fn dial(
    w: &mut Wire,
    c: &Config,
    id: &str,
    cert: &[u8],
    pass: &str,
    otp: Option<String>,
    baseline: bool,
) -> Result<()> {
    w.0.codec_mut().set_max_packet_length(65536);
    let p = identify(cert, &c.root()?, id)?;
    let pk = sign::PublicKey::from_slice(&p.pk).context("bad host public key")?;
    let hello = rd::Message::parse_from_bytes(&packet(w).await?)?;
    let peer = identify(&hello.signed_id().id, &pk, id)?;
    ensure!(capability(&peer), "target does not support NekoTunnel v1");
    let picked = tcp::kx_version_for(peer.kx_version);
    ensure!(picked == 1, "split keys required");
    let (a, b) = box_::gen_keypair();
    let key = secretbox::gen_key();
    let sealed = box_::seal(
        &key.0,
        &box_::Nonce([0; 24]),
        &box_::PublicKey::from_slice(&peer.pk).context("invalid ephemeral key")?,
        &b,
    );
    let mut reply = rd::PublicKey {
        asymmetric_value: a.0.to_vec().into(),
        symmetric_value: sealed.into(),
        kx_version: picked,
        ..Default::default()
    };
    mark(&mut reply);
    let mut msg = rd::Message::new();
    msg.set_public_key(reply);
    w.send(&msg).await?;
    w.set_key_split(
        key,
        true,
        &KxTranscript {
            initiator_pk: &a.0,
            responder_pk: &peer.pk,
            advertised: peer.kx_version,
            picked,
        },
    )?;
    let hash = rd::Message::parse_from_bytes(&packet(w).await?)?;
    let hash = hash.hash();
    ensure!(
        hash.challenge.len() >= 32 && !hash.salt.is_empty(),
        "invalid challenge"
    );
    let transcript = binding(&peer.pk, &a.0, &hash.challenge);
    let secret = sk(c)?;
    let sig = sign::sign_detached(&transcript, &secret);
    let manual_approve = pass.is_empty();
    let response = if manual_approve {
        String::new()
    } else {
        B64.encode(proof(&h1(pass, &hash.salt), &hash.challenge))
    };
    let login = Auth {
        id: c.id.clone(),
        id_signature: B64
            .encode(sign::sign_detached(&id_binding(&transcript, &c.id), &secret).to_bytes()),
        key: B64.encode(c.pk()?.0),
        signature: B64.encode(sig.to_bytes()),
        response,
        otp,
        baseline,
        manual_approve,
    };
    w.send_raw(serde_json::to_vec(&login)?).await?;
    let reply = packet(w).await?;
    if !manual_approve && reply == b"password_rejected" {
        return Err(PasswordRejected.into());
    }
    ensure!(reply == V1, "tunnel login refused");
    Ok(())
}

#[derive(Default, Clone)]
pub struct Attempts(Arc<Mutex<Vec<Instant>>>);
impl Attempts {
    fn check(&self) -> Result<()> {
        let mut recent = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("login unavailable"))?;
        recent.retain(|t| t.elapsed() < Duration::from_secs(60));
        ensure!(recent.len() < 12, "login rate limit");
        recent.push(Instant::now());
        Ok(())
    }
    fn success(&self) {
        if let Ok(mut m) = self.0.lock() {
            m.pop();
        }
    }
}
pub enum Access {
    Named(crate::approval::Controller),
    Baseline(Option<crate::approval::TemporaryLease>),
    Legacy(
        Box<rd::LoginRequest>,
        Option<crate::approval::TemporaryLease>,
    ),
}

pub async fn accept(w: &mut Wire, c: &Config, limits: &Attempts, policy: u64) -> Result<Access> {
    accept_with_hub(w, c, limits, policy, None).await
}

pub async fn accept_with_hub(
    w: &mut Wire,
    c: &Config,
    limits: &Attempts,
    policy: u64,
    hub: Option<&Arc<crate::approval::ApprovalHub>>,
) -> Result<Access> {
    w.0.codec_mut().set_max_packet_length(65536);
    let (a, b) = box_::gen_keypair();
    let advertised = tcp::KX_VERSION_LATEST;
    let mut info = IdPk {
        id: c.id.clone(),
        pk: a.0.to_vec().into(),
        kx_version: advertised,
        ..Default::default()
    };
    mark(&mut info);
    let mut msg = rd::Message::new();
    msg.set_signed_id(rd::SignedId {
        id: sign::sign(&info.write_to_bytes()?, &sk(c)?).into(),
        ..Default::default()
    });
    w.send(&msg).await?;
    let reply = rd::Message::parse_from_bytes(&packet(w).await?)?;
    let pk = reply.public_key();
    let named = capability(pk);
    let files = policy & (1 << 3) != 0 && c.legacy_files.is_some();
    let terminal = policy & (1 << 6) != 0 && c.legacy_terminal;
    let port_forward = policy & (1 << 7) != 0 && c.legacy_port_forward;
    if named {
        ensure!(policy & (1 << 7) != 0, "tunnel disallowed by policy")
    } else {
        ensure!(
            cfg!(target_os = "linux") && c.totp.is_none() && (files || terminal || port_forward),
            "legacy disabled"
        )
    }
    let picked = pk.kx_version;
    ensure!(
        picked <= advertised && (!named || picked == 1),
        "unsupported KX"
    );
    let key = tcp::Encrypt::decode(&pk.symmetric_value, &pk.asymmetric_value, &b)?;
    if picked == 1 {
        w.set_key_split(
            key,
            false,
            &KxTranscript {
                initiator_pk: &pk.asymmetric_value,
                responder_pk: &a.0,
                advertised,
                picked,
            },
        )?;
    } else {
        w.set_key(key)
    }
    let challenge = uuid::Uuid::new_v4().simple().to_string();
    let mut msg = rd::Message::new();
    msg.set_hash(rd::Hash {
        salt: c.salt.clone(),
        challenge: challenge.clone(),
        ..Default::default()
    });
    w.send(&msg).await?;
    let login = packet(w).await?;
    let expected = if c.verifier.is_empty() {
        None
    } else {
        Some(proof(&B64.decode(&c.verifier)?, &challenge))
    };
    let password_match = |cand: &[u8]| -> (bool, Option<u64>) {
        if c.auth_mode == crate::approval::AuthMode::Approve || cand.is_empty() {
            return (false, None);
        }
        let generation = hub.and_then(|h| {
            let (password, generation) = h.temporary();
            memcmp(cand, &proof(&h1(&password, &c.salt), &challenge)).then_some(generation)
        });
        (
            expected.as_ref().is_some_and(|e| memcmp(cand, e)) || generation.is_some(),
            generation,
        )
    };
    if !named {
        let mut msg = rd::Message::parse_from_bytes(&login)?;
        // A classic controller sends an empty request before showing its
        // password dialog, and may send TestDelay keepalives while the user
        // types the password. Never accept click-to-approve or desktop fallback.
        let mut attempts_left = 4u8;
        while attempts_left > 0 {
            match msg.union {
                Some(rd::message::Union::TestDelay(t)) if t.from_client => {
                    let mut reply = rd::Message::new();
                    reply.set_test_delay(t);
                    w.send(&reply).await?;
                    msg = rd::Message::parse_from_bytes(&packet(w).await?)?;
                    continue;
                }
                Some(rd::message::Union::Misc(m)) if m.has_close_reason() => {
                    bail!("legacy client closed")
                }
                Some(rd::message::Union::LoginRequest(_)) => {}
                _ => {
                    msg = rd::Message::parse_from_bytes(&packet(w).await?)?;
                    continue;
                }
            }
            attempts_left -= 1;
            let lr = msg.take_login_request();
            let enabled = (lr.has_file_transfer() && files)
                || (lr.has_terminal() && terminal)
                || (lr.has_port_forward() && port_forward);
            if enabled && !lr.password.is_empty() {
                limits.check()?;
                let (valid, generation) = password_match(&lr.password);
                if valid && c.allowlist.permits(&lr.my_id, None) {
                    let lease = generation.zip(hub).map(|(g, h)| h.lease(g)).transpose()?;
                    limits.success();
                    return Ok(Access::Legacy(Box::new(lr), lease));
                }
            }
            let mut error = rd::LoginResponse::new();
            error.set_error(
                if !enabled {
                    "Unsupported connection type"
                } else if lr.password.is_empty() {
                    "Empty Password"
                } else {
                    "Wrong Password"
                }
                .into(),
            );
            msg.set_login_response(error);
            w.send(&msg).await?;
            ensure!(enabled, "legacy mode refused");
            msg = rd::Message::parse_from_bytes(&packet(w).await?)?;
        }
        bail!("legacy login refused")
    }
    limits.check()?;
    let auth: Auth = serde_json::from_slice(&login)?;
    let key_granted = !c.granted(&auth.key).is_empty();
    let response = B64.decode(&auth.response).unwrap_or_default();
    let (pw_ok, generation) = password_match(&response);
    let signing = sign::PublicKey::from_slice(&B64.decode(&auth.key)?).context("bad client key")?;
    let sig = sign::Signature::from_bytes(&B64.decode(&auth.signature)?)
        .map_err(|_| anyhow::anyhow!("bad signature"))?;
    let transcript = binding(&a.0, &pk.asymmetric_value, &challenge);
    let valid = sign::verify_detached(&sig, &transcript, &signing);
    let signed_id = (6..=64).contains(&auth.id.len())
        && auth
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        && B64
            .decode(&auth.id_signature)
            .ok()
            .and_then(|bytes| sign::Signature::from_bytes(&bytes).ok())
            .is_some_and(|sig| {
                sign::verify_detached(&sig, &id_binding(&transcript, &auth.id), &signing)
            });
    let admitted =
        !c.allowlist.enabled || (signed_id && c.allowlist.permits(&auth.id, Some(&auth.key)));
    let controller = crate::approval::Controller {
        client_id: if signed_id { auth.id } else { String::new() },
        services: c.granted(&auth.key).to_vec(),
        key: auth.key,
        temporary: generation,
    };
    let otp = match &c.totp {
        None => true,
        Some(secret) => {
            use totp_rs::{Algorithm, Secret, TOTP};
            let totp = TOTP::new(
                Algorithm::SHA1,
                6,
                1,
                30,
                Secret::Encoded(secret.clone()).to_bytes()?,
            )?;
            totp.check_current(auth.otp.as_deref().unwrap_or_default())?
        }
    };
    let approved = if pw_ok {
        true
    } else if auth.manual_approve
        && auth.response.is_empty()
        && !auth.baseline
        && c.auth_mode != crate::approval::AuthMode::Password
        && key_granted
        && valid
        && otp
        && admitted
    {
        match hub {
            Some(h) => {
                // hbbr expires an idle pair after 30s. Preserve the single
                // approval deadline and request ID while waiting up to 60s.
                // Existing v1 clients already skip encrypted empty frames.
                let decision = h.request(controller.clone());
                tokio::pin!(decision);
                loop {
                    tokio::select! {
                        biased;
                        _ = packet(w) => bail!("approval cancelled"),
                        allowed = &mut decision => break allowed,
                        _ = tokio::time::sleep(Duration::from_secs(10)) => {
                            tokio::time::timeout(Duration::from_secs(4), w.send_raw(Vec::new())).await??;
                        }
                    }
                }
            }
            None => false,
        }
    } else {
        false
    };
    if !key_granted || !approved || !valid || !otp || !admitted {
        // Keep multi-factor and policy failures indistinguishable.
        let password_only = !pw_ok
            && !auth.manual_approve
            && !auth.baseline
            && response.len() == 32
            && c.totp.is_none()
            && c.auth_mode != crate::approval::AuthMode::Approve
            && valid
            && signed_id
            && admitted
            && key_granted;
        let reason: &[u8] = if password_only {
            b"password_rejected"
        } else {
            b"refused"
        };
        w.send_raw(reason.to_vec()).await?;
        bail!("login refused")
    }
    limits.success();
    if auth.baseline {
        ensure!(
            c.allowed(&controller.key, "echo") && c.services["echo"] == "builtin:echo",
            "baseline disabled"
        );
        let lease = generation.zip(hub).map(|(g, h)| h.lease(g)).transpose()?;
        w.send_raw(V1.to_vec()).await?;
        return Ok(Access::Baseline(lease));
    }
    w.send_raw(V1.to_vec()).await?;
    Ok(Access::Named(controller))
}
