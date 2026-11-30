//! Purpose-specific protected proof storage; no fabricated Broker connection or
//! plaintext export. Reuses reviewed XChaCha20-Poly1305 encrypt/decrypt primitives.
use super::super::{BootstrapSecret, random};
use super::{AwsIdentityError as E, PossessionChallenge};
use crate::controller_keys::{
    ControllerKey,
    rewrap::{PAGE, RewrapError},
    secret_broker::crypto::{decrypt, encrypt, rewrap_dek},
};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection, sqlite::SqliteRow};
use zeroize::Zeroizing;
pub(super) struct Envelope {
    pub dn: [u8; 24],
    pub wn: [u8; 24],
    pub wrapped: Vec<u8>,
    pub ciphertext: Vec<u8>,
}
fn aad(k: &ControllerKey, c: &PossessionChallenge) -> Result<Vec<u8>, E> {
    let mut a = b"rolvya/aws-protected-bootstrap/content/v1\0".to_vec();
    for v in [
        &k.metadata.installation.0[..],
        &k.metadata.key.0[..],
        &k.metadata.key_version.to_be_bytes()[..],
        &c.scope_bytes()?[..],
    ] {
        a.extend_from_slice(&(v.len() as u32).to_be_bytes());
        a.extend_from_slice(v);
    }
    Ok(a)
}
fn wrap(aad: &[u8], dn: &[u8], cipher: &[u8]) -> Vec<u8> {
    let mut a = aad.to_vec();
    a.extend_from_slice(b"\0rolvya/aws-protected-bootstrap/dek-wrap/v1\0");
    a.extend_from_slice(dn);
    a.extend_from_slice(&Sha256::digest(cipher));
    a
}
pub(super) fn seal(
    k: &ControllerKey,
    c: &PossessionChallenge,
    s: &BootstrapSecret,
) -> Result<Envelope, E> {
    let d = random::<32>().map_err(|_| E::KeyUnavailable)?;
    let dn = *random::<24>().map_err(|_| E::KeyUnavailable)?;
    let wn = *random::<24>().map_err(|_| E::KeyUnavailable)?;
    if dn == wn {
        return Err(E::KeyUnavailable);
    }
    let a = aad(k, c)?;
    let ciphertext = encrypt(&d, &dn, &a, s.0.0.as_bytes()).map_err(|_| E::Integrity)?;
    let wrapped = encrypt(
        k.wrapping_material(),
        &wn,
        &wrap(&a, &dn, &ciphertext),
        &d[..],
    )
    .map_err(|_| E::Integrity)?;
    Ok(Envelope {
        dn,
        wn,
        wrapped,
        ciphertext,
    })
}
pub(super) fn open(
    k: &ControllerKey,
    c: &PossessionChallenge,
    e: &Envelope,
) -> Result<BootstrapSecret, E> {
    if e.dn == e.wn || e.wrapped.len() != 48 || e.ciphertext.len() != 80 {
        return Err(E::Integrity);
    }
    let a = aad(k, c)?;
    let dek = decrypt(
        k.wrapping_material(),
        &e.wn,
        &wrap(&a, &e.dn, &e.ciphertext),
        &e.wrapped,
    )
    .map_err(|_| E::Integrity)?;
    let key: &[u8; 32] = dek.as_slice().try_into().map_err(|_| E::Integrity)?;
    let plain: Zeroizing<Vec<u8>> =
        decrypt(key, &e.dn, &a, &e.ciphertext).map_err(|_| E::Integrity)?;
    let text = std::str::from_utf8(&plain).map_err(|_| E::Integrity)?;
    BootstrapSecret::parse(text.to_owned()).map_err(|_| E::Integrity)
}

// Same reviewed KEK/DEK primitive, separately domain-bound to an immutable verifier
// launch. This is private credential custody, never a Broker plaintext API.
pub(super) fn seal_verifier(k: &ControllerKey, request: &str, plain: &[u8]) -> Result<Envelope, E> {
    if plain.is_empty() || plain.len() > 4096 {
        return Err(E::ResourceLimit);
    }
    let d = random::<32>().map_err(|_| E::KeyUnavailable)?;
    let dn = *random::<24>().map_err(|_| E::KeyUnavailable)?;
    let wn = *random::<24>().map_err(|_| E::KeyUnavailable)?;
    if dn == wn {
        return Err(E::KeyUnavailable);
    }
    let a = verifier_aad(k, request)?;
    let ciphertext = encrypt(&d, &dn, &a, plain).map_err(|_| E::Integrity)?;
    let wrapped = encrypt(
        k.wrapping_material(),
        &wn,
        &wrap(&a, &dn, &ciphertext),
        &d[..],
    )
    .map_err(|_| E::Integrity)?;
    Ok(Envelope {
        dn,
        wn,
        wrapped,
        ciphertext,
    })
}
pub(super) fn open_verifier(
    k: &ControllerKey,
    request: &str,
    e: &Envelope,
) -> Result<Zeroizing<Vec<u8>>, E> {
    if e.dn == e.wn || e.wrapped.len() != 48 || !(17..=4112).contains(&e.ciphertext.len()) {
        return Err(E::Integrity);
    }
    let a = verifier_aad(k, request)?;
    let dek = decrypt(
        k.wrapping_material(),
        &e.wn,
        &wrap(&a, &e.dn, &e.ciphertext),
        &e.wrapped,
    )
    .map_err(|_| E::Integrity)?;
    let d: &[u8; 32] = dek.as_slice().try_into().map_err(|_| E::Integrity)?;
    decrypt(d, &e.dn, &a, &e.ciphertext).map_err(|_| E::Integrity)
}
fn verifier_aad(k: &ControllerKey, request: &str) -> Result<Vec<u8>, E> {
    if request.len() != 64
        || !request
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(E::Integrity);
    }
    let mut a = b"rolvya/fargate-independent-verifier/credential/v1\0".to_vec();
    for v in [
        &k.metadata.installation.0[..],
        &k.metadata.key.0[..],
        &k.metadata.key_version.to_be_bytes()[..],
        request.as_bytes(),
    ] {
        a.extend_from_slice(&(v.len() as u32).to_be_bytes());
        a.extend_from_slice(v);
    }
    Ok(a)
}

fn envelope(r: &SqliteRow, wrapped: &str) -> Result<Envelope, RewrapError> {
    let nonce = |name: &str| -> Result<[u8; 24], RewrapError> {
        r.try_get::<Vec<u8>, _>(name)?
            .try_into()
            .map_err(|_| RewrapError)
    };
    Ok(Envelope {
        dn: nonce("data_nonce")?,
        wn: nonce("wrap_nonce")?,
        wrapped: r.try_get(wrapped)?,
        ciphertext: r.try_get("ciphertext")?,
    })
}
fn rewrap(
    current: &ControllerKey,
    next: &ControllerKey,
    aad: &[u8],
    e: &Envelope,
) -> Result<Envelope, RewrapError> {
    let (wn, wrapped) = rewrap_dek(
        current,
        next,
        (&e.dn, &e.wn),
        &wrap(aad, &e.dn, &e.ciphertext),
        &e.wrapped,
    )
    .map_err(|_| RewrapError)?;
    Ok(Envelope {
        dn: e.dn,
        wn,
        wrapped,
        ciphertext: e.ciphertext.clone(),
    })
}
/// Every retained proof, whatever its state. The record and its MAC do not change.
pub(in crate::controller_keys) async fn rewrap_challenges(
    c: &mut SqliteConnection,
    current: &ControllerKey,
    next: Option<&ControllerKey>,
) -> Result<u64, RewrapError> {
    let (mut done, mut last) = (0, i64::MIN);
    loop {
        let rows = sqlx::query("SELECT rowid AS position,record,key_id,key_version,data_nonce,wrap_nonce,wrapped_dek,ciphertext FROM aws_protected_challenges WHERE rowid>? ORDER BY rowid LIMIT ?")
            .bind(last)
            .bind(PAGE)
            .fetch_all(&mut *c)
            .await?;
        if rows.is_empty() {
            return Ok(done);
        }
        for r in rows {
            last = r.try_get("position")?;
            if r.try_get::<Vec<u8>, _>("key_id")? != current.wrapping().key.0
                || r.try_get::<i64, _>("key_version")? != current.wrapping().key_version as i64
            {
                return Err(RewrapError);
            }
            let challenge: PossessionChallenge =
                serde_json::from_str(r.try_get("record")?).map_err(|_| RewrapError)?;
            let e = envelope(&r, "wrapped_dek")?;
            drop(open(current, &challenge, &e).map_err(|_| RewrapError)?);
            if let Some(next) = next {
                let aad = aad(current, &challenge).map_err(|_| RewrapError)?;
                let e = rewrap(current, next, &aad, &e)?;
                drop(open(next, &challenge, &e).map_err(|_| RewrapError)?);
                let n = sqlx::query("UPDATE aws_protected_challenges SET key_id=?,key_version=?,wrap_nonce=?,wrapped_dek=? WHERE rowid=?")
                    .bind(next.wrapping().key.0.as_slice())
                    .bind(next.wrapping().key_version as i64)
                    .bind(e.wn.as_slice())
                    .bind(e.wrapped)
                    .bind(last)
                    .execute(&mut *c)
                    .await?
                    .rows_affected();
                if n != 1 {
                    return Err(RewrapError);
                }
            }
            done += 1;
        }
    }
}
/// Protected verifier copies. Their identity is the recorded launch request digest.
pub(in crate::controller_keys) async fn rewrap_verifiers(
    c: &mut SqliteConnection,
    current: &ControllerKey,
    next: Option<&ControllerKey>,
) -> Result<u64, RewrapError> {
    let (mut done, mut last) = (0, i64::MIN);
    loop {
        let rows = sqlx::query("SELECT b.rowid AS position,b.data_nonce,b.wrap_nonce,b.wrapped,b.ciphertext,b.wrap_key_version,l.request_digest FROM aws_verifier_bootstrap b JOIN aws_launch_requests l USING(project_id,attempt_id,purpose) WHERE b.rowid>? ORDER BY b.rowid LIMIT ?")
            .bind(last)
            .bind(PAGE)
            .fetch_all(&mut *c)
            .await?;
        if rows.is_empty() {
            return Ok(done);
        }
        for r in rows {
            last = r.try_get("position")?;
            if r.try_get::<i64, _>("wrap_key_version")? != current.wrapping().key_version as i64 {
                return Err(RewrapError);
            }
            let request: String = r.try_get("request_digest")?;
            let e = envelope(&r, "wrapped")?;
            drop(open_verifier(current, &request, &e).map_err(|_| RewrapError)?);
            if let Some(next) = next {
                let aad = verifier_aad(current, &request).map_err(|_| RewrapError)?;
                let e = rewrap(current, next, &aad, &e)?;
                drop(open_verifier(next, &request, &e).map_err(|_| RewrapError)?);
                let n = sqlx::query("UPDATE aws_verifier_bootstrap SET wrap_key_version=?,wrap_nonce=?,wrapped=? WHERE rowid=?")
                    .bind(next.wrapping().key_version as i64)
                    .bind(e.wn.as_slice())
                    .bind(e.wrapped)
                    .bind(last)
                    .execute(&mut *c)
                    .await?
                    .rows_affected();
                if n != 1 {
                    return Err(RewrapError);
                }
            }
            done += 1;
        }
    }
}
