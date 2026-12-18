//! "Always keep on this device", for a folder served as a FUSE mount: a file that is not
//! downloaded has no object to carry the pin, so the store keeps it, by the binding it
//! follows.

use crate::model::{CloudItemId, CloudItemReference, DriveId};
use crate::{TreeError, TreeStore};

impl TreeStore {
    /// The bindings that carry a pin of their own; an exception is none.
    pub fn pins(&self) -> Result<Vec<CloudItemReference>, TreeError> {
        let mut statement = self.conn.prepare_cached("SELECT drive_id, id FROM pins WHERE is_kept = 1 ORDER BY drive_id, id")?;
        let pins = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
        Ok(pins.into_iter().filter_map(|(drive, item)| Some(CloudItemReference { drive_id: DriveId::new(drive)?, item_id: CloudItemId::new(item) })).collect())
    }

    /// Puts the pin on `binding`, or takes it off.
    pub fn set_pin(&self, binding: &CloudItemReference, pinned: bool) -> Result<(), TreeError> {
        let sql = if pinned { "INSERT OR IGNORE INTO pins (drive_id, id) VALUES (?1, ?2)" } else { "DELETE FROM pins WHERE drive_id = ?1 AND id = ?2" };
        self.conn.prepare_cached(sql)?.execute([binding.drive_id.as_str(), binding.item_id.as_str()])?;
        Ok(())
    }
}
