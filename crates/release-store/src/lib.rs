//! The catalogs' releases on disk (ADR 0008): one redb file. The core holds each catalog's
//! heads and reads a release whole, by its id, when a sheet needs it.
//!
//! The file is a cache. A file that doesn't open as a store is made again; one that another
//! launcher holds is left as it is, and [`DiskReleases::open`] says so: the app then keeps the
//! releases in memory.

mod records;

use std::path::Path;

use launcher_api::Release;
use launcher_core::{ReleaseHead, ReleaseStore, standing};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};

/// Each catalog's stamp ([`records::Stamp`]), by the catalog's name.
const COPIES: TableDefinition<&str, &[u8]> = TableDefinition::new("copies");
/// Each catalog's heads, in their order, by the catalog's name.
const HEADS: TableDefinition<&str, &[u8]> = TableDefinition::new("heads");
/// Each release whole, by [`body_key`].
const BODIES: TableDefinition<&str, &[u8]> = TableDefinition::new("bodies");

/// The memory redb may use for its pages. It holds at most half of it of a write's pages, so
/// a big catalog's write stays small too.
const CACHE_BYTES: usize = 8 << 20;

/// A release's key: its catalog's name, a NUL, and its id. A catalog's releases are the keys
/// from `<catalog>\0` up to `<catalog>\x01`.
fn body_key(catalog: &str, id: &str) -> String {
    format!("{catalog}\0{id}")
}

/// The keys of `catalog`'s releases.
fn bodies_of(catalog: &str) -> (String, String) {
    (format!("{catalog}\0"), format!("{catalog}\u{1}"))
}

/// The releases in a redb file.
pub struct DiskReleases {
    db: Database,
}

impl DiskReleases {
    /// The store in the file at `path`. A file it can't read as a store is made again. An
    /// error when another launcher holds the file, or no file can be made there.
    pub fn open(path: &Path) -> Result<Self, String> {
        match open(path) {
            Ok(db) => return Ok(Self { db }),
            Err(Opened::Held) => return Err(format!("{} is open in another launcher", path.display())),
            Err(Opened::Other(e)) => {
                tracing::warn!(path = %path.display(), error = %e, "the release store is made again")
            }
        }
        std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        match open(path) {
            Ok(db) => Ok(Self { db }),
            Err(Opened::Held) => Err(format!("{} is open in another launcher", path.display())),
            Err(Opened::Other(e)) => Err(format!("{}: {e}", path.display())),
        }
    }

    fn try_heads(&self, catalog: &str, copy: &str) -> Result<Option<Vec<ReleaseHead>>, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let (copies, heads) = match (txn.open_table(COPIES), txn.open_table(HEADS)) {
            (Ok(copies), Ok(heads)) => (copies, heads),
            (Err(redb::TableError::TableDoesNotExist(_)), _) | (_, Err(redb::TableError::TableDoesNotExist(_))) => {
                return Ok(None);
            }
            (Err(e), _) | (_, Err(e)) => return Err(e.to_string()),
        };
        let Some(stamp) = copies.get(catalog).map_err(|e| e.to_string())? else { return Ok(None) };
        if records::read_stamp(stamp.value())? != records::Stamp::of(copy) {
            return Ok(None);
        }
        let Some(kept) = heads.get(catalog).map_err(|e| e.to_string())? else { return Ok(None) };
        records::read_heads(kept.value()).map(Some)
    }

    fn try_put(&self, catalog: &str, copy: &str, releases: &[Release]) -> Result<(), String> {
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut bodies = txn.open_table(BODIES).map_err(|e| e.to_string())?;
            let (low, high) = bodies_of(catalog);
            bodies.retain_in(low.as_str()..high.as_str(), |_, _| false).map_err(|e| e.to_string())?;
            let mut heads = Vec::new();
            for release in standing(releases) {
                let key = body_key(catalog, &release.id);
                bodies.insert(key.as_str(), records::body(release)?.as_slice()).map_err(|e| e.to_string())?;
                heads.push(ReleaseHead::of(release));
            }
            let mut kept = txn.open_table(HEADS).map_err(|e| e.to_string())?;
            kept.insert(catalog, records::heads(heads)?.as_slice()).map_err(|e| e.to_string())?;
            let mut copies = txn.open_table(COPIES).map_err(|e| e.to_string())?;
            copies.insert(catalog, records::stamp(&records::Stamp::of(copy))?.as_slice()).map_err(|e| e.to_string())?;
        }
        // An error before here drops the write: the store keeps what it had.
        txn.commit().map_err(|e| e.to_string())
    }

    fn try_releases(&self, catalog: &str, ids: &[&str]) -> Result<Vec<Release>, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let bodies = match txn.open_table(BODIES) {
            Ok(bodies) => bodies,
            Err(redb::TableError::TableDoesNotExist(_)) => return Ok(Vec::new()),
            Err(e) => return Err(e.to_string()),
        };
        let mut found = Vec::new();
        for id in ids {
            let Some(body) = bodies.get(body_key(catalog, id).as_str()).map_err(|e| e.to_string())? else { continue };
            // A record that doesn't read is no release: the next copy writes it again.
            match records::release(body.value()) {
                Ok(release) => found.push(release),
                Err(e) => tracing::warn!(catalog, id, error = %e, "a release in the store doesn't read"),
            }
        }
        Ok(found)
    }

    fn try_catalogs(&self) -> Result<Vec<String>, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let copies = match txn.open_table(COPIES) {
            Ok(copies) => copies,
            Err(redb::TableError::TableDoesNotExist(_)) => return Ok(Vec::new()),
            Err(e) => return Err(e.to_string()),
        };
        let mut names = Vec::new();
        for entry in copies.iter().map_err(|e| e.to_string())? {
            let (name, _) = entry.map_err(|e| e.to_string())?;
            names.push(name.value().to_owned());
        }
        Ok(names)
    }

    fn try_forget(&self, catalog: &str) -> Result<(), String> {
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut bodies = txn.open_table(BODIES).map_err(|e| e.to_string())?;
            let (low, high) = bodies_of(catalog);
            bodies.retain_in(low.as_str()..high.as_str(), |_, _| false).map_err(|e| e.to_string())?;
            txn.open_table(HEADS).map_err(|e| e.to_string())?.remove(catalog).map_err(|e| e.to_string())?;
            txn.open_table(COPIES).map_err(|e| e.to_string())?.remove(catalog).map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())
    }
}

impl ReleaseStore for DiskReleases {
    fn heads(&self, catalog: &str, copy: &str) -> Option<Vec<ReleaseHead>> {
        self.try_heads(catalog, copy)
            .inspect_err(|e| tracing::warn!(catalog, error = %e, "the release store's heads don't read"))
            .ok()
            .flatten()
    }

    fn put(&self, catalog: &str, copy: &str, releases: &[Release]) -> Result<(), String> {
        self.try_put(catalog, copy, releases)
    }

    fn releases(&self, catalog: &str, ids: &[&str]) -> Vec<Release> {
        self.try_releases(catalog, ids)
            .inspect_err(|e| tracing::warn!(catalog, error = %e, "the release store doesn't read"))
            .unwrap_or_default()
    }

    fn forget(&self, catalog: &str) {
        if let Err(e) = self.try_forget(catalog) {
            tracing::warn!(catalog, error = %e, "the release store didn't forget a catalog");
        }
    }

    fn catalogs(&self) -> Vec<String> {
        self.try_catalogs()
            .inspect_err(|e| tracing::warn!(error = %e, "the release store's catalogs don't read"))
            .unwrap_or_default()
    }
}

/// Why a file didn't open as a store.
enum Opened {
    /// Another launcher holds it.
    Held,
    Other(String),
}

/// Opens the file at `path` as a store, or makes one there. redb may panic on a file changed
/// outside it; that is a file it can't read, too.
fn open(path: &Path) -> Result<Database, Opened> {
    let opened = std::panic::catch_unwind(|| Database::builder().set_cache_size(CACHE_BYTES).create(path));
    match opened {
        Ok(Ok(db)) => Ok(db),
        // Another launcher, maybe of another redb, holds the file: it isn't this one's to make again.
        Ok(Err(redb::DatabaseError::DatabaseAlreadyOpen | redb::DatabaseError::LockProtocolMismatch)) => {
            Err(Opened::Held)
        }
        Ok(Err(e)) => Err(Opened::Other(e.to_string())),
        Err(_) => Err(Opened::Other("the file isn't a store".into())),
    }
}

#[cfg(test)]
mod tests {
    use launcher_core::ReleaseStore;

    use super::DiskReleases;

    #[test]
    fn the_store_on_disk_keeps_the_contract() {
        let dir = tempfile::tempdir().unwrap();
        launcher_testkit::contract::release_store(&DiskReleases::open(&dir.path().join("releases.redb")).unwrap());
    }

    #[test]
    fn a_copy_kept_on_disk_is_there_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("releases.redb");
        let release = launcher_testkit::contract::full_release("aa");
        DiskReleases::open(&path).unwrap().put("svc/PS5", "v1", std::slice::from_ref(&release)).unwrap();
        let store = DiskReleases::open(&path).unwrap();
        assert_eq!(store.heads("svc/PS5", "v1"), Some(vec![launcher_core::ReleaseHead::of(&release)]));
        assert_eq!(store.releases("svc/PS5", &["aa"]), [release]);
    }

    #[test]
    fn a_file_that_is_no_store_is_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("releases.redb");
        std::fs::write(&path, b"not a store, only some words that a store would never begin with").unwrap();
        let store = DiskReleases::open(&path).unwrap();
        assert!(store.heads("svc/PS5", "v1").is_none());
        launcher_testkit::contract::release_store(&store);
    }

    #[test]
    fn a_record_that_does_not_read_is_no_copy_and_no_release() {
        let dir = tempfile::tempdir().unwrap();
        let store = DiskReleases::open(&dir.path().join("releases.redb")).unwrap();
        let release = launcher_testkit::contract::full_release("aa");
        store.put("svc/PS5", "v1", std::slice::from_ref(&release)).unwrap();
        let txn = store.db.begin_write().unwrap();
        txn.open_table(super::HEADS).unwrap().insert("svc/PS5", [0xff_u8; 3].as_slice()).unwrap();
        let key = super::body_key("svc/PS5", "aa");
        txn.open_table(super::BODIES).unwrap().insert(key.as_str(), [0xff_u8; 3].as_slice()).unwrap();
        txn.commit().unwrap();
        assert!(store.heads("svc/PS5", "v1").is_none(), "the core then puts the copy again");
        assert!(store.releases("svc/PS5", &["aa"]).is_empty());
    }

    /// The bytes of a record. When they change, change [`super::records::FORMAT`] too, and
    /// these bytes: a store of the format before is then filled again, not misread.
    #[test]
    fn a_record_s_bytes_change_only_with_its_format() {
        let release = launcher_api::Release {
            id: "aa".into(),
            title: "Bolt".into(),
            size_bytes: Some(5),
            facts: vec![launcher_api::Fact::new(launcher_api::FactKind::Genre, "Genre", "Action")],
            metadata: Some(launcher_api::GameMetadata {
                cover: Some(launcher_api::ImageSource::Url("u".into())),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(super::records::FORMAT, 1);
        let bytes = super::records::body(&release).unwrap();
        assert_eq!(bytes, PINNED, "{bytes:?}");
    }

    const PINNED: &[u8] = &[
        2, 97, 97, 0, 0, 0, 0, 0, 4, 66, 111, 108, 116, 0, 0, 1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 1, 0, 1, 117, 0, 0, 0, 0, 0, 1, 9, 5, 71, 101, 110, 114, 101, 6, 65, 99, 116, 105, 111, 110, 0, 0,
    ];

    #[test]
    fn a_file_another_launcher_holds_is_left_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("releases.redb");
        let first = DiskReleases::open(&path).unwrap();
        first.put("svc/PS5", "v1", &[launcher_testkit::contract::full_release("aa")]).unwrap();
        assert!(DiskReleases::open(&path).is_err(), "a second open of a held file fails");
        assert!(first.heads("svc/PS5", "v1").is_some(), "and leaves the file as it was");
    }
}
