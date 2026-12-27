//! Backup envelopes. Version 2 is written and read in chunks, so memory use does not grow
//! with the database. Version 1, one authenticated message, stays readable.
//!
//! Version 2 is the STREAM construction over XChaCha20-Poly1305:
//!
//! ```text
//! "ROLVYAOP2" | 19 random bytes | chunk 0 | chunk 1 | ...
//! nonce of chunk i = 19 random bytes | i as u32 big endian | 1 for the last chunk, else 0
//! ```
//!
//! Every chunk holds 256 KiB of plaintext, the last one 1 byte to 256 KiB, each followed by
//! its tag. Position and end are part of the nonce, so a reordered, repeated, missing or
//! appended chunk and a truncated file all fail authentication. The plaintext is the same
//! as in version 1: manifest length as u32 big endian, manifest, database.
use super::backup::{BackupKey, BackupManifest};
use super::files::MAX_BACKUP_BYTES;
use super::*;
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce, aead::AeadInOut};
use std::io::{self, BufRead, BufReader, Read, Write};

const MAGIC_V1: &[u8; 9] = b"ROLVYAOP1";
const MAGIC: &[u8; 9] = b"ROLVYAOP2";
pub(super) const BACKUP_DOMAIN_V1: &[u8] = b"rolvya/sqlite-backup/xchacha20poly1305/v1\0";
const BACKUP_DOMAIN: &[u8] = b"rolvya/sqlite-backup/xchacha20poly1305-stream/v2\0";
pub(super) const CHUNK: usize = 256 * 1024;
const TAG: usize = 16;
const PREFIX: usize = 19;
const HEADER: usize = MAGIC.len() + PREFIX;
const MAX_MANIFEST: usize = 131072;
const MAX_PLAIN: usize = 4 + MAX_MANIFEST + MAX_BACKUP_BYTES;
/// The largest envelope of either version.
pub(super) const MAX_ENVELOPE: usize = HEADER + MAX_PLAIN + MAX_PLAIN.div_ceil(CHUNK) * TAG;

fn nonce(prefix: &[u8; PREFIX], index: u32, last: bool) -> XNonce {
    let mut n = [0; 24];
    n[..PREFIX].copy_from_slice(prefix);
    n[PREFIX..23].copy_from_slice(&index.to_be_bytes());
    n[23] = u8::from(last);
    n.into()
}
fn cipher(key: &BackupKey) -> Result<XChaCha20Poly1305, OperationError> {
    XChaCha20Poly1305::new_from_slice(key.material()).map_err(|_| OperationError::Integrity)
}

/// The sealed envelope as a byte stream. It reads the database while a destination reads it.
pub(super) struct Sealed<R> {
    cipher: XChaCha20Poly1305,
    prefix: [u8; PREFIX],
    plain: io::Chain<io::Cursor<Vec<u8>>, R>,
    /// Plaintext bytes not yet sealed.
    remaining: usize,
    index: u32,
    buffer: Zeroizing<Vec<u8>>,
    position: usize,
    digest: Sha256,
}
impl<R: Read> Sealed<R> {
    /// `database` must yield exactly the number of bytes the manifest declares.
    pub(super) fn new(
        key: &BackupKey,
        manifest: &[u8],
        database: R,
        database_bytes: u64,
    ) -> Result<Self, OperationError> {
        let database_bytes =
            usize::try_from(database_bytes).map_err(|_| OperationError::ResourceLimit)?;
        if manifest.len() > MAX_MANIFEST || database_bytes > MAX_BACKUP_BYTES {
            return Err(OperationError::ResourceLimit);
        }
        let mut prefix = [0; PREFIX];
        getrandom::fill(&mut prefix).map_err(|_| OperationError::Unavailable)?;
        let mut head = Vec::with_capacity(4 + manifest.len());
        head.extend((manifest.len() as u32).to_be_bytes());
        head.extend(manifest);
        let mut buffer = Zeroizing::new(Vec::with_capacity(CHUNK + TAG));
        buffer.extend(MAGIC);
        buffer.extend(prefix);
        Ok(Self {
            cipher: cipher(key)?,
            prefix,
            remaining: head.len() + database_bytes,
            plain: io::Cursor::new(head).chain(database),
            index: 0,
            digest: Sha256::new_with_prefix(&*buffer),
            buffer,
            position: 0,
        })
    }
    /// SHA-256 of the complete envelope; an error while any of it is unread.
    pub(super) fn digest(self) -> Result<String, OperationError> {
        if self.remaining != 0 || self.position != self.buffer.len() {
            return Err(OperationError::Storage);
        }
        Ok(hex(&self.digest.finalize()))
    }
}
impl<R: Read> Read for Sealed<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.position == self.buffer.len() && self.remaining > 0 {
            let length = self.remaining.min(CHUNK);
            self.buffer.resize(length, 0);
            self.plain.read_exact(&mut self.buffer)?;
            self.remaining -= length;
            let nonce = nonce(&self.prefix, self.index, self.remaining == 0);
            self.cipher
                .encrypt_in_place(&nonce, BACKUP_DOMAIN, &mut *self.buffer)
                .map_err(|_| io::Error::other("backup encryption failed"))?;
            self.index += 1;
            self.digest.update(&*self.buffer);
            self.position = 0;
        }
        let n = out.len().min(self.buffer.len() - self.position);
        out[..n].copy_from_slice(&self.buffer[self.position..self.position + n]);
        self.position += n;
        Ok(n)
    }
}

/// An envelope whose every byte was authenticated.
pub(super) struct Opened {
    pub(super) manifest: BackupManifest,
    /// SHA-256 of the complete envelope.
    pub(super) digest: String,
}
/// Splits authenticated plaintext into manifest and database.
struct Payload<'a> {
    head: Vec<u8>,
    sink: &'a mut dyn Write,
    bytes: usize,
    digest: Sha256,
}
impl Payload<'_> {
    fn head_length(&self) -> Result<usize, OperationError> {
        let Some(n) = self.head.first_chunk::<4>() else {
            return Ok(4);
        };
        let n = u32::from_be_bytes(*n) as usize;
        if n > MAX_MANIFEST {
            return Err(OperationError::Integrity);
        }
        Ok(4 + n)
    }
    fn push(&mut self, mut plain: &[u8]) -> Result<(), OperationError> {
        loop {
            let missing = self.head_length()? - self.head.len();
            if missing == 0 {
                break;
            }
            if plain.is_empty() {
                return Ok(());
            }
            let (head, rest) = plain.split_at(missing.min(plain.len()));
            self.head.extend(head);
            plain = rest;
        }
        self.bytes += plain.len();
        if self.bytes > MAX_BACKUP_BYTES {
            return Err(OperationError::Integrity);
        }
        self.digest.update(plain);
        self.sink
            .write_all(plain)
            .map_err(|_| OperationError::Storage)
    }
    fn finish(self, envelope: Sha256) -> Result<Opened, OperationError> {
        let complete = self.head.len() >= 4 && self.head.len() == self.head_length()?;
        let manifest: BackupManifest = complete
            .then(|| serde_json::from_slice(&self.head[4..]).ok())
            .flatten()
            .ok_or(OperationError::Integrity)?;
        if manifest.version != 1
            || manifest.database_bytes != self.bytes as u64
            || manifest.database_sha256 != hex(&self.digest.finalize())
            || !config::digest(&manifest.id)
            || manifest.external_artifact_bytes_included
        {
            return Err(OperationError::Integrity);
        }
        Ok(Opened {
            manifest,
            digest: hex(&envelope.finalize()),
        })
    }
}
/// Authenticates a complete envelope and writes its database to `sink`. On an error the sink
/// may already hold authenticated but incomplete data, which the caller must discard.
pub(super) fn open(
    key: &BackupKey,
    source: impl Read,
    sink: &mut dyn Write,
) -> Result<Opened, OperationError> {
    let mut source = BufReader::with_capacity(65536, source.take(MAX_ENVELOPE as u64 + 1));
    let mut magic = [0; MAGIC.len()];
    exact(&mut source, &mut magic)?;
    let mut digest = Sha256::new_with_prefix(magic);
    let mut payload = Payload {
        head: Vec::new(),
        sink,
        bytes: 0,
        digest: Sha256::new(),
    };
    let cipher = cipher(key)?;
    let mut buffer = Zeroizing::new(Vec::new());
    match &magic {
        MAGIC => {
            let mut prefix = [0; PREFIX];
            exact(&mut source, &mut prefix)?;
            digest.update(prefix);
            let mut index = 0u32;
            loop {
                buffer.clear();
                source
                    .by_ref()
                    .take((CHUNK + TAG) as u64)
                    .read_to_end(&mut buffer)
                    .map_err(|_| OperationError::Storage)?;
                let last = source
                    .fill_buf()
                    .map_err(|_| OperationError::Storage)?
                    .is_empty();
                digest.update(&*buffer);
                cipher
                    .decrypt_in_place(&nonce(&prefix, index, last), BACKUP_DOMAIN, &mut *buffer)
                    .map_err(|_| OperationError::Integrity)?;
                payload.push(&buffer)?;
                if last {
                    break;
                }
                index += 1;
            }
        }
        MAGIC_V1 => {
            let mut nonce = [0; 24];
            exact(&mut source, &mut nonce)?;
            digest.update(nonce);
            // One message: it must be complete in memory before any of it is authentic.
            source
                .read_to_end(&mut buffer)
                .map_err(|_| OperationError::Storage)?;
            digest.update(&*buffer);
            cipher
                .decrypt_in_place(&nonce.into(), BACKUP_DOMAIN_V1, &mut *buffer)
                .map_err(|_| OperationError::Integrity)?;
            payload.push(&buffer)?;
        }
        _ => return Err(OperationError::Integrity),
    }
    payload.finish(digest)
}
fn exact(source: &mut impl Read, bytes: &mut [u8]) -> Result<(), OperationError> {
    source.read_exact(bytes).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => OperationError::Integrity,
        _ => OperationError::Storage,
    })
}
/// SHA-256 and length of a file, read in chunks.
pub(super) fn file_digest(mut file: impl Read) -> Result<(String, u64), OperationError> {
    struct Hash(Sha256);
    impl Write for Hash {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut hash = Hash(Sha256::new());
    let bytes = io::copy(&mut file, &mut hash).map_err(|_| OperationError::Storage)?;
    Ok((hex(&hash.0.finalize()), bytes))
}
