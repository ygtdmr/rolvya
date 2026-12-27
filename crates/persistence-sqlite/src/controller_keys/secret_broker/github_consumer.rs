//! Private trusted operations only. Never returns App private-key bytes.
use super::*;
use crate::controller_keys::github_app::{self as git, GitError as E, RepositoryBinding};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use sha2::Sha256;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SigningKey<'a> {
    format: u16,
    app_id: i64,
    pkcs8: &'a str,
}
/// GitHub issues App keys as PKCS#1 PEM only; the stored record and the signer use
/// PKCS#8. Any other label, an encrypted key or extra text is refused.
pub(in crate::controller_keys) fn pkcs8_from_pem(pem: &[u8]) -> Result<Zeroizing<Vec<u8>>, E> {
    /// `AlgorithmIdentifier { rsaEncryption, NULL }` after `version 0`.
    const HEADER: &[u8] = &[
        0x02, 0x01, 0x00, 0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01,
        0x01, 0x05, 0x00,
    ];
    fn der(tag: u8, parts: &[&[u8]]) -> Result<Zeroizing<Vec<u8>>, E> {
        let len = u16::try_from(parts.iter().map(|p| p.len()).sum::<usize>())
            .map_err(|_| E::InvalidInput)?;
        // Sized up front: growing would leave an unwiped copy behind.
        let mut out = Zeroizing::new(Vec::with_capacity(usize::from(len) + 4));
        out.push(tag);
        match len {
            0..=0x7f => out.push(len as u8),
            0x80..=0xff => out.extend([0x81, len as u8]),
            _ => {
                out.push(0x82);
                out.extend(len.to_be_bytes());
            }
        }
        for p in parts {
            out.extend_from_slice(p);
        }
        Ok(out)
    }
    let body = std::str::from_utf8(pem)
        .ok()
        .and_then(|s| {
            s.trim_end()
                .strip_prefix("-----BEGIN RSA PRIVATE KEY-----")?
                .strip_suffix("-----END RSA PRIVATE KEY-----")
        })
        .ok_or(E::InvalidInput)?;
    let mut compact = Zeroizing::new(String::with_capacity(body.len()));
    compact.extend(body.chars().filter(|c| !matches!(c, '\r' | '\n')));
    let pkcs1 = Zeroizing::new(
        STANDARD
            .decode(compact.as_bytes())
            .map_err(|_| E::InvalidInput)?,
    );
    let inner = der(0x04, &[&pkcs1])?;
    der(0x30, &[HEADER, &inner])
}
/// The Broker record body the signer reads. Refuses anything that is not an RSA key of
/// at least 2048 bits.
pub(in crate::controller_keys) fn signing_record(
    app: i64,
    pkcs8: &[u8],
) -> Result<Zeroizing<String>, E> {
    let pair = ring::signature::RsaKeyPair::from_pkcs8(pkcs8).map_err(|_| E::InvalidInput)?;
    if pair.public().modulus_len() < 256 {
        return Err(E::InvalidInput);
    }
    let encoded = Zeroizing::new(STANDARD.encode(pkcs8));
    Ok(Zeroizing::new(format!(
        "{{\"format\":1,\"app_id\":{app},\"pkcs8\":\"{}\"}}",
        encoded.as_str()
    )))
}
pub(in crate::controller_keys) async fn references(
    c: &mut sqlx::SqliteConnection,
    k: &ControllerKey,
    b: &RepositoryBinding,
) -> Result<(), E> {
    for (r, p) in [
        (&b.signing_key, "github-app-signing"),
        (&b.webhook_secret, "github-webhook"),
    ] {
        let s = r.scope(&b.project, p)?;
        current_reference_in(
            c,
            k,
            &s,
            SecretVersion::new(r.version).map_err(|_| E::InvalidInput)?,
        )
        .await
        .map_err(|_| E::Revoked)?;
    }
    Ok(())
}
async fn value(
    c: &mut sqlx::SqliteConnection,
    k: &ControllerKey,
    b: &git::consent::Consent,
    purpose: &str,
    now: i64,
) -> Result<SecretValue, E> {
    let current = git::consent::current(c, k, &b.binding.project, now).await?;
    if current.version != b.version {
        return Err(E::Revoked);
    }
    let r = if purpose == "github-app-signing" {
        &b.binding.signing_key
    } else {
        &b.binding.webhook_secret
    };
    let s = r.scope(&b.binding.project, purpose)?;
    current_reference_in(
        c,
        k,
        &s,
        SecretVersion::new(r.version).map_err(|_| E::Integrity)?,
    )
    .await
    .map_err(|_| E::Revoked)?;
    let e = store::load(
        c,
        &s,
        SecretVersion::new(r.version).map_err(|_| E::Integrity)?,
    )
    .await
    .map_err(|_| E::Integrity)?;
    crypto::open(k, &e).map_err(|_| E::Integrity)
}
/// RC-04 offline build only: the public half of the consented App key, as its
/// owner would register it at the simulated remote. No private bytes leave.
#[cfg(feature = "offline-validation")]
pub(in crate::controller_keys) async fn offline_public_key(
    c: &mut sqlx::SqliteConnection,
    k: &ControllerKey,
    b: &git::consent::Consent,
) -> Result<Vec<u8>, E> {
    use ring::signature::KeyPair;
    references(c, k, &b.binding).await?;
    let scope = b
        .binding
        .signing_key
        .scope(&b.binding.project, "github-app-signing")?;
    let version = SecretVersion::new(b.binding.signing_key.version).map_err(|_| E::Integrity)?;
    let envelope = store::load(c, &scope, version)
        .await
        .map_err(|_| E::Integrity)?;
    let plain = crypto::open(k, &envelope).map_err(|_| E::Integrity)?;
    let v: SigningKey<'_> = serde_json::from_slice(&plain.0).map_err(|_| E::Integrity)?;
    let der = Zeroizing::new(STANDARD.decode(v.pkcs8).map_err(|_| E::Integrity)?);
    let pair = ring::signature::RsaKeyPair::from_pkcs8(&der).map_err(|_| E::Integrity)?;
    Ok(pair.public_key().as_ref().to_vec())
}
pub(in crate::controller_keys) async fn jwt(
    c: &mut sqlx::SqliteConnection,
    k: &ControllerKey,
    b: &git::consent::Consent,
    now: i64,
) -> Result<Zeroizing<String>, E> {
    let plain = value(c, k, b, "github-app-signing", now).await?;
    if plain.0.len() > 16384 {
        return Err(E::ResourceLimit);
    }
    let v: SigningKey<'_> = serde_json::from_slice(&plain.0).map_err(|_| E::Integrity)?;
    if v.format != 1 || v.app_id != b.binding.app.get() {
        return Err(E::Integrity);
    }
    let der = Zeroizing::new(STANDARD.decode(v.pkcs8).map_err(|_| E::Integrity)?);
    let pair = ring::signature::RsaKeyPair::from_pkcs8(&der).map_err(|_| E::Integrity)?;
    let claims = serde_json::json!({"iat":now.checked_sub(60).ok_or(E::InvalidInput)?,"exp":now.checked_add(540).ok_or(E::InvalidInput)?,"iss":b.binding.app.get().to_string()});
    let header = URL_SAFE_NO_PAD.encode(b"{\"alg\":\"RS256\",\"typ\":\"JWT\"}");
    let input = Zeroizing::new(format!(
        "{header}.{}",
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).map_err(|_| E::Integrity)?)
    ));
    let mut signature = vec![0u8; pair.public().modulus_len()];
    pair.sign(
        &ring::signature::RSA_PKCS1_SHA256,
        &ring::rand::SystemRandom::new(),
        input.as_bytes(),
        &mut signature,
    )
    .map_err(|_| E::Integrity)?;
    Ok(Zeroizing::new(format!(
        "{}.{}",
        input.as_str(),
        URL_SAFE_NO_PAD.encode(signature)
    )))
}
pub(in crate::controller_keys) async fn verify_webhook(
    c: &mut sqlx::SqliteConnection,
    k: &ControllerKey,
    b: &git::consent::Consent,
    now: i64,
    body: &[u8],
    tag: &[u8],
) -> Result<(), E> {
    // Webhooks may still arrive after a restrictive event: current key custody,
    // immutable binding and current Broker version are checked, but an already-held
    // binding must remain able to authenticate another revocation event.
    let r = &b.binding.webhook_secret;
    let s = r.scope(&b.binding.project, "github-webhook")?;
    current_reference_in(
        c,
        k,
        &s,
        SecretVersion::new(r.version).map_err(|_| E::Integrity)?,
    )
    .await
    .map_err(|_| E::Revoked)?;
    let e = store::load(
        c,
        &s,
        SecretVersion::new(r.version).map_err(|_| E::Integrity)?,
    )
    .await
    .map_err(|_| E::Integrity)?;
    let plain = crypto::open(k, &e).map_err(|_| E::Integrity)?;
    if !(32..=128).contains(&plain.0.len()) {
        return Err(E::Integrity);
    }
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(&plain.0).map_err(|_| E::Integrity)?;
    m.update(body);
    let _ = now;
    m.verify_slice(tag).map_err(|_| E::Denied)
}
