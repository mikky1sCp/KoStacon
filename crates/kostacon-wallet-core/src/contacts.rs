//! Local address book: contacts are stored per wallet in `contacts.json`.
//! Names, addresses and notes are public metadata, never private keys.

use crate::error::WalletError;
use crate::security::unix_now;
use kostacon_crypto::Address;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const CONTACTS_VERSION: u32 = 1;
pub const MAX_CONTACT_NAME_LEN: usize = 64;
pub const MAX_CONTACT_NOTE_LEN: usize = 256;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Contact {
    pub id: u64,
    pub name: String,
    pub address: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub created_at: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContactDraft {
    pub name: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct ContactFile {
    version: u32,
    next_id: u64,
    contacts: Vec<Contact>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContactExport {
    pub version: u32,
    pub contacts: Vec<ContactDraft>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContactImportReport {
    pub imported: usize,
    pub skipped: usize,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ImportInput {
    Wrapped {
        #[serde(default)]
        version: u32,
        contacts: Vec<ContactDraft>,
    },
    List(Vec<ContactDraft>),
}

/// Per-wallet address book. Every mutation writes the JSON file immediately.
#[derive(Clone, Debug)]
pub struct ContactBook {
    path: PathBuf,
    version: u32,
    next_id: u64,
    contacts: Vec<Contact>,
}

fn contact_err(message: impl Into<String>) -> WalletError {
    WalletError::Contact(message.into())
}

fn validate_draft(draft: &ContactDraft) -> Result<(String, String, String), WalletError> {
    let name = draft.name.trim();
    if name.is_empty() {
        return Err(contact_err("contact name must not be empty"));
    }
    if name.chars().count() > MAX_CONTACT_NAME_LEN {
        return Err(contact_err(format!(
            "contact name is longer than {MAX_CONTACT_NAME_LEN} characters"
        )));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(contact_err(
            "contact name must not contain control characters",
        ));
    }
    let note = draft.note.trim();
    if note.chars().count() > MAX_CONTACT_NOTE_LEN {
        return Err(contact_err(format!(
            "contact note is longer than {MAX_CONTACT_NOTE_LEN} characters"
        )));
    }
    if note
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(contact_err("contact note contains control characters"));
    }
    let raw_address = draft.address.trim();
    let decoded = Address::decode(raw_address)
        .map_err(|e| contact_err(format!("invalid contact address: {e}")))?;
    // Store the canonical encoding rather than whatever whitespace/case the
    // user typed. Address::decode already verifies the checksum.
    Ok((name.to_string(), decoded.encode(), note.to_string()))
}

impl ContactBook {
    /// Open (or lazily create) an address book at `path`. A missing file is an
    /// empty book; an existing malformed or future-version file is an error.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, WalletError> {
        let path = path.into();
        match std::fs::read(&path) {
            Ok(bytes) => {
                let file: ContactFile = serde_json::from_slice(&bytes)
                    .map_err(|e| contact_err(format!("parse {}: {e}", path.display())))?;
                if file.version != CONTACTS_VERSION {
                    return Err(contact_err(format!(
                        "unsupported contacts file version {} (this build reads version {CONTACTS_VERSION})",
                        file.version
                    )));
                }
                for c in &file.contacts {
                    let (_, address, _) = validate_draft(&ContactDraft {
                        name: c.name.clone(),
                        address: c.address.clone(),
                        note: c.note.clone(),
                    })
                    .map_err(|e| contact_err(format!("stored contact {}: {e}", c.id)))?;
                    if c.address != address {
                        return Err(contact_err(format!(
                            "stored contact {} has a non-canonical address",
                            c.id
                        )));
                    }
                }
                let max_id = file.contacts.iter().map(|c| c.id).max().unwrap_or(0);
                // `next_id` in the file is already the next free id, so it must
                // not be incremented again on load (doing so skipped ids on
                // every reopen). Only advance it if the stored value is stale.
                Ok(Self {
                    path,
                    version: file.version,
                    next_id: file.next_id.max(max_id.saturating_add(1)).max(1),
                    contacts: file.contacts,
                })
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self {
                path,
                version: CONTACTS_VERSION,
                next_id: 1,
                contacts: Vec::new(),
            }),
            Err(err) => Err(WalletError::io(&format!("read {}", path.display()), err)),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn contacts(&self) -> &[Contact] {
        &self.contacts
    }

    pub fn len(&self) -> usize {
        self.contacts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.contacts.is_empty()
    }

    pub fn get(&self, id: u64) -> Option<&Contact> {
        self.contacts.iter().find(|c| c.id == id)
    }

    fn save(&self) -> Result<(), WalletError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| WalletError::io("create contacts directory", e))?;
        }
        let file = ContactFile {
            version: CONTACTS_VERSION,
            next_id: self.next_id,
            contacts: self.contacts.clone(),
        };
        let data = serde_json::to_vec_pretty(&file)?;
        std::fs::write(&self.path, data)
            .map_err(|e| WalletError::io(&format!("write {}", self.path.display()), e))
    }

    fn address_in_use(&self, address: &str, except_id: Option<u64>) -> bool {
        self.contacts
            .iter()
            .any(|c| Some(c.id) != except_id && c.address == address)
    }

    pub fn add(&mut self, draft: &ContactDraft) -> Result<Contact, WalletError> {
        let (name, address, note) = validate_draft(draft)?;
        if self.address_in_use(&address, None) {
            return Err(contact_err("a contact with this address already exists"));
        }
        let id = self.next_id;
        let contact = Contact {
            id,
            name,
            address,
            note,
            created_at: unix_now(),
        };
        self.contacts.push(contact.clone());
        self.next_id = self.next_id.saturating_add(1);
        self.save()?;
        Ok(contact)
    }

    /// Replace every editable field of contact `id`.
    pub fn edit(&mut self, id: u64, draft: &ContactDraft) -> Result<Contact, WalletError> {
        let (name, address, note) = validate_draft(draft)?;
        if self.address_in_use(&address, Some(id)) {
            return Err(contact_err("another contact already uses this address"));
        }
        let contact = self
            .contacts
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| contact_err(format!("contact {id} not found")))?;
        contact.name = name;
        contact.address = address;
        contact.note = note;
        let updated = contact.clone();
        self.save()?;
        Ok(updated)
    }

    pub fn remove(&mut self, id: u64) -> Result<Contact, WalletError> {
        let pos = self
            .contacts
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| contact_err(format!("contact {id} not found")))?;
        let removed = self.contacts.remove(pos);
        self.save()?;
        Ok(removed)
    }

    pub fn export(&self) -> ContactExport {
        ContactExport {
            version: CONTACTS_VERSION,
            contacts: self
                .contacts
                .iter()
                .map(|c| ContactDraft {
                    name: c.name.clone(),
                    address: c.address.clone(),
                    note: c.note.clone(),
                })
                .collect(),
        }
    }

    pub fn export_json(&self) -> Result<String, WalletError> {
        Ok(serde_json::to_string_pretty(&self.export())?)
    }

    /// Import contacts. `replace = true` clears the existing book first. In
    /// merge mode entries whose address is already present are skipped and
    /// reported; invalid entries always fail the whole import.
    pub fn import_json(
        &mut self,
        json: &str,
        replace: bool,
    ) -> Result<ContactImportReport, WalletError> {
        let input: ImportInput = serde_json::from_str(json)
            .map_err(|e| contact_err(format!("invalid contacts JSON: {e}")))?;
        let (version, drafts) = match input {
            ImportInput::Wrapped { version, contacts } => (version, contacts),
            ImportInput::List(contacts) => (CONTACTS_VERSION, contacts),
        };
        if version != CONTACTS_VERSION {
            return Err(contact_err(format!(
                "unsupported contacts import version {version} (expected {CONTACTS_VERSION})"
            )));
        }
        // Validate everything before mutating so a bad file cannot leave the
        // address book half-imported.
        let mut valid = Vec::with_capacity(drafts.len());
        for (line, draft) in drafts.iter().enumerate() {
            let checked = validate_draft(draft)
                .map_err(|e| contact_err(format!("contact #{}: {e}", line + 1)))?;
            valid.push(checked);
        }
        let previous = self.contacts.clone();
        let previous_next = self.next_id;
        if replace {
            self.contacts.clear();
            // Keep next_id monotonic so any external references never collide.
        }
        let mut imported = 0;
        let mut skipped = 0;
        let now = unix_now();
        for (name, address, note) in valid {
            if self.address_in_use(&address, None) {
                skipped += 1;
                continue;
            }
            let id = self.next_id;
            self.next_id = self.next_id.saturating_add(1);
            self.contacts.push(Contact {
                id,
                name,
                address,
                note,
                created_at: now,
            });
            imported += 1;
        }
        if let Err(err) = self.save() {
            self.contacts = previous;
            self.next_id = previous_next;
            return Err(err);
        }
        Ok(ContactImportReport { imported, skipped })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address() -> String {
        let w = kostacon_wallet::Wallet::from_seed([7u8; 32]);
        w.address_at(0).encode()
    }

    #[test]
    fn add_edit_remove_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("contacts.json");
        let mut book = ContactBook::open(&path).unwrap();
        assert!(book.is_empty());
        let addr = address();
        let alice = book
            .add(&ContactDraft {
                name: " Alice ".into(),
                address: format!("  {addr} "),
                note: "rent".into(),
            })
            .unwrap();
        assert_eq!(alice.name, "Alice");
        assert_eq!(alice.address, addr);
        assert_eq!(alice.id, 1);

        // Duplicate addresses are rejected.
        assert!(book
            .add(&ContactDraft {
                name: "Other".into(),
                address: addr.clone(),
                note: String::new(),
            })
            .is_err());

        let edited = book
            .edit(
                alice.id,
                &ContactDraft {
                    name: "Alice B.".into(),
                    address: addr.clone(),
                    note: "updated".into(),
                },
            )
            .unwrap();
        assert_eq!(edited.name, "Alice B.");
        assert_eq!(edited.note, "updated");

        // Reopening reads the persisted state.
        let reopened = ContactBook::open(&path).unwrap();
        assert_eq!(reopened.len(), 1);
        assert_eq!(reopened.contacts()[0].name, "Alice B.");
        let mut reopened = reopened;
        // Reopening must not skip ids: the next contact after reopen is #2.
        let second = reopened
            .add(&ContactDraft {
                name: "Second".into(),
                address: {
                    let w = kostacon_wallet::Wallet::from_seed([8u8; 32]);
                    w.address_at(0).encode()
                },
                note: String::new(),
            })
            .unwrap();
        assert_eq!(second.id, 2);
        let removed = reopened.remove(alice.id).unwrap();
        assert_eq!(removed.id, alice.id);
        assert!(reopened.get(alice.id).is_none());
    }

    #[test]
    fn rejects_invalid_address_and_bad_notes() {
        let dir = tempfile::tempdir().unwrap();
        let mut book = ContactBook::open(dir.path().join("contacts.json")).unwrap();
        let addr = address();
        let invalid = addr[..addr.len() - 1].to_string();
        assert!(book
            .add(&ContactDraft {
                name: "Bad".into(),
                address: invalid,
                note: String::new(),
            })
            .is_err());
        assert!(book
            .add(&ContactDraft {
                name: "   ".into(),
                address: addr.clone(),
                note: String::new(),
            })
            .is_err());
        assert!(book
            .add(&ContactDraft {
                name: "Long".into(),
                address: addr,
                note: "x".repeat(MAX_CONTACT_NOTE_LEN + 1),
            })
            .is_err());
        assert!(book.is_empty());
    }

    #[test]
    fn export_import_merge_and_replace() {
        let dir = tempfile::tempdir().unwrap();
        let mut book = ContactBook::open(dir.path().join("a.json")).unwrap();
        let w = kostacon_wallet::Wallet::from_seed([9u8; 32]);
        for i in 0..3 {
            book.add(&ContactDraft {
                name: format!("Contact {i}"),
                address: w.address_at(i).encode(),
                note: format!("note {i}"),
            })
            .unwrap();
        }
        let exported = book.export_json().unwrap();
        assert!(!exported.contains("created_at"));

        let mut target = ContactBook::open(dir.path().join("b.json")).unwrap();
        let report = target.import_json(&exported, false).unwrap();
        assert_eq!(report.imported, 3);
        assert_eq!(report.skipped, 0);
        // A second merge skips duplicates.
        let report = target.import_json(&exported, false).unwrap();
        assert_eq!(report.imported, 0);
        assert_eq!(report.skipped, 3);
        assert_eq!(target.len(), 3);

        // Replace mode keeps IDs monotonic and swaps the set.
        let replacement = ContactExport {
            version: 1,
            contacts: vec![ContactDraft {
                name: "Only".into(),
                address: w.address_at(5).encode(),
                note: String::new(),
            }],
        };
        let report = target
            .import_json(&serde_json::to_string(&replacement).unwrap(), true)
            .unwrap();
        assert_eq!(report.imported, 1);
        assert_eq!(target.len(), 1);
        assert!(target.contacts()[0].id > 3);
    }

    #[test]
    fn import_is_all_or_nothing_and_checks_versions() {
        let dir = tempfile::tempdir().unwrap();
        let mut book = ContactBook::open(dir.path().join("c.json")).unwrap();
        let addr = address();
        let bad = serde_json::json!({"version": 1, "contacts": [
            {"name": "Good", "address": addr},
            {"name": "Bad", "address": "kst1notanaddress"}
        ]});
        assert!(book.import_json(&bad.to_string(), true).is_err());
        assert!(book.is_empty());
        let future = serde_json::json!({"version": 2, "contacts": []});
        assert!(book.import_json(&future.to_string(), true).is_err());
    }
}
