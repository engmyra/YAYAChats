//! How a backup is sealed: with the backup key's public half, kept in the
//! settings so backups run unattended and only its secret half, which
//! natizap shows once and never keeps, opens them — or with a password
//! (age's scrypt passphrase recipient), which the user types again to
//! restore. Age cannot mix a passphrase with other recipients, so a
//! backup uses the key or the password, never both.

use std::io::{BufRead, Write};
use std::str::FromStr as _;

use age::secrecy::ExposeSecret as _;
use age::secrecy::SecretString;
use age::stream::{StreamReader, StreamWriter};
use age::{Decryptor, Encryptor, pq, scrypt};

use crate::BackupError;

/// The secret half: what the user keeps to restore.
pub(crate) struct BackupKey(pq::Identity);

impl BackupKey {
    /// A new key, and its public half.
    pub(crate) fn generate() -> (Self, Lock) {
        let identity = pq::Identity::generate();
        let lock = Lock(identity.to_public());
        (Self(identity), lock)
    }

    /// Reads a key as [`Self::text`] wrote it, ignoring spaces and line
    /// breaks a copy may have picked up.
    pub(crate) fn parse(text: &str) -> Result<Self, BackupError> {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        pq::Identity::from_str(&compact.to_uppercase())
            .map(Self)
            .map_err(|_| BackupError::BadKey)
    }

    /// The key as the user writes it down.
    pub(crate) fn text(&self) -> String {
        self.0.to_string().expose_secret().to_owned()
    }

    /// Opens a backup sealed with this key's lock.
    pub(crate) fn open<R: BufRead>(&self, sealed: R) -> Result<StreamReader<R>, BackupError> {
        let decryptor = Decryptor::new_buffered(sealed).map_err(|_| BackupError::NotABackup)?;
        decryptor
            .decrypt(std::iter::once(&self.0 as &dyn age::Identity))
            .map_err(|_| BackupError::WrongKey)
    }
}

impl std::fmt::Debug for BackupKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BackupKey(..)")
    }
}

/// The public half: seals backups, opens none.
#[derive(Clone)]
pub(crate) struct Lock(pq::Recipient);

impl Lock {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        pq::Recipient::from_str(text.trim()).ok().map(Self)
    }

    pub(crate) fn text(&self) -> String {
        self.0.to_string()
    }

    /// Seals what is written to `out`; the writer's `finish` ends it.
    pub(crate) fn seal<W: Write>(&self, out: W) -> Result<StreamWriter<W>, BackupError> {
        Encryptor::with_recipients(std::iter::once(&self.0 as &dyn age::Recipient))
            .map_err(|error| BackupError::Seal(error.to_string()))?
            .wrap_output(out)
            .map_err(|error| BackupError::Seal(error.to_string()))
    }
}

impl std::fmt::Debug for Lock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lock(..)")
    }
}

/// What seals a new backup: the key's public half, or a password.
#[derive(Clone)]
pub(crate) enum Sealer {
    Key(Lock),
    Password(String),
}

impl Sealer {
    /// Seals what is written to `out`; the writer's `finish` ends it.
    pub(crate) fn seal<W: Write>(&self, out: W) -> Result<StreamWriter<W>, BackupError> {
        match self {
            Self::Key(lock) => lock.seal(out),
            Self::Password(password) => {
                Encryptor::with_user_passphrase(SecretString::from(password.clone()))
                    .wrap_output(out)
                    .map_err(|error| BackupError::Seal(error.to_string()))
            }
        }
    }

    /// The password, when this seals with one: a backup sealed with it
    /// can be verified whole before it goes anywhere.
    pub(crate) fn password(&self) -> Option<&str> {
        match self {
            Self::Key(_) => None,
            Self::Password(password) => Some(password),
        }
    }
}

impl std::fmt::Debug for Sealer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Key(_) => "Sealer::Key(..)",
            Self::Password(_) => "Sealer::Password(..)",
        })
    }
}

/// What opens a backup: its key's secret half, or its password.
pub(crate) enum Opener {
    Key(BackupKey),
    Password(String),
}

impl Opener {
    /// Reads what the user typed to restore: a backup key when it looks
    /// like one, else the backup's password.
    pub(crate) fn parse(text: &str) -> Result<Self, BackupError> {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.to_uppercase().starts_with("AGE-SECRET-KEY") {
            return BackupKey::parse(text).map(Self::Key);
        }
        if text.is_empty() {
            return Err(BackupError::BadKey);
        }
        Ok(Self::Password(text.to_owned()))
    }

    /// Opens a backup sealed for this key or password.
    pub(crate) fn open<R: BufRead>(&self, sealed: R) -> Result<StreamReader<R>, BackupError> {
        match self {
            Self::Key(key) => key.open(sealed),
            Self::Password(password) => {
                let decryptor =
                    Decryptor::new_buffered(sealed).map_err(|_| BackupError::NotABackup)?;
                let identity = scrypt::Identity::new(SecretString::from(password.clone()));
                decryptor
                    .decrypt(std::iter::once(&identity as &dyn age::Identity))
                    .map_err(|_| BackupError::WrongKey)
            }
        }
    }
}

impl std::fmt::Debug for Opener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Key(_) => "Opener::Key(..)",
            Self::Password(_) => "Opener::Password(..)",
        })
    }
}

/// Whether the file `sealed` starts with an age header sealed the way
/// `password` says: a passphrase header, or a recipient (key) header.
/// This is all that can be checked of a key-sealed backup here, where
/// only the public half is kept.
pub(crate) fn header_matches<R: BufRead>(sealed: R, password: bool) -> bool {
    Decryptor::new_buffered(sealed).is_ok_and(|decryptor| decryptor.is_scrypt() == password)
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::*;

    #[test]
    fn opens_only_with_its_own_key() -> Result<(), Box<dyn std::error::Error>> {
        let (key, lock) = BackupKey::generate();
        let mut sealed = lock.seal(Vec::new())?;
        sealed.write_all(b"hello")?;
        let sealed = sealed.finish()?;
        let mut opened = Vec::new();
        key.open(sealed.as_slice())?.read_to_end(&mut opened)?;
        assert_eq!(opened, b"hello");
        let (other, _) = BackupKey::generate();
        assert!(matches!(
            other.open(sealed.as_slice()),
            Err(BackupError::WrongKey)
        ));
        Ok(())
    }

    #[test]
    fn a_password_seals_and_opens_and_a_key_does_not() -> Result<(), Box<dyn std::error::Error>> {
        let sealer = Sealer::Password("correct horse".into());
        let mut sealed = sealer.seal(Vec::new())?;
        sealed.write_all(b"hello")?;
        let sealed = sealed.finish()?;
        let opener = Opener::parse("correct horse")?;
        let mut opened = Vec::new();
        opener.open(sealed.as_slice())?.read_to_end(&mut opened)?;
        assert_eq!(opened, b"hello");
        let wrong = Opener::parse("wrong horse")?;
        assert!(matches!(
            wrong.open(sealed.as_slice()),
            Err(BackupError::WrongKey)
        ));
        let (key, _) = BackupKey::generate();
        assert!(matches!(
            Opener::Key(key).open(sealed.as_slice()),
            Err(BackupError::WrongKey)
        ));
        Ok(())
    }

    #[test]
    fn reads_a_key_back_however_it_was_copied() {
        let (key, lock) = BackupKey::generate();
        let text = key.text();
        let (head, tail) = text.split_at(20);
        let copied = format!("  {}\n{} ", head.to_lowercase(), tail);
        assert_eq!(
            BackupKey::parse(&copied).map(|key| key.text()).ok(),
            Some(text)
        );
        assert!(Lock::parse(&lock.text()).is_some());
        assert!(matches!(
            BackupKey::parse("AGE-SECRET-KEY-PQ-1XYZ"),
            Err(BackupError::BadKey)
        ));
    }
}
