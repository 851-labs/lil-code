//! Presentation metadata has its own signed rows. Section deletion hides
//! every reference to the retired ID, even ones still on an offline device.
//! A read never scans the transcript or needs an execution owner online.

mod order;
mod rows;

use crate::kinds;
use crate::{Db, Error, Result};
use miso_protocol::{Grouping, Placement, Section, Sidebar, valid_label};
use order::place;

impl Db {
    /// Resolve the shared layout. Only callers with an unfiltered read grant
    /// may see the result, including names of sections with no visible rows.
    pub fn sidebar(&self) -> Result<Sidebar> {
        let mut members = self.members(None)?;
        let sections = self
            .sections()?
            .into_iter()
            .map(|(row, name)| {
                let thread_ids = members
                    .remove(&row.id)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|r| r.id)
                    .collect();
                Section {
                    section_id: row.id,
                    name,
                    thread_ids,
                }
            })
            .collect();
        Ok(Sidebar {
            group_by: self.find(kinds::GROUPING, "sidebar")?.unwrap_or_default(),
            pinned_thread_ids: self.pins()?.into_iter().map(|r| r.id).collect(),
            sections,
        })
    }

    /// This preference has no effect on stored placement or routing.
    pub fn group_threads(&self, group_by: Grouping) -> Result<()> {
        self.write(kinds::GROUPING, "sidebar", &group_by)
    }

    fn require_section(&self, id: &str) -> Result<()> {
        self.read(kinds::SECTION, id).map(|_| ())
    }

    fn write_name(&self, id: &str, name: &str) -> Result<()> {
        if !valid_label(name, 120) || self.contains_credential(name, None)? {
            return Err(Error::invalid("Choose a valid section name"));
        }
        self.write(kinds::SECTION, id, &name.to_owned())
    }

    /// Append a section with a newly generated ID inside the request transaction.
    pub fn create_section(&self, id: &str, name: &str) -> Result<()> {
        self.write_name(id, name)?;
        self.order_section(id, None)
    }

    /// A rename only changes the name, leaving a concurrent move intact.
    pub fn rename_section(&self, id: &str, name: &str) -> Result<()> {
        self.require_section(id)?;
        self.write_name(id, name)
    }

    /// Reorder an existing section by its next neighbor.
    pub fn move_section(&self, id: &str, before: Option<&str>) -> Result<()> {
        self.require_section(id)?;
        self.order_section(id, before)
    }

    fn order_section(&self, id: &str, before: Option<&str>) -> Result<()> {
        let rows = self.sections()?.into_iter().map(|(row, _)| row).collect();
        place(rows, id, before, |key, position| {
            self.write(kinds::SECTION_ORDER, key, &position)
        })
    }

    /// Retire the ID without overwriting any thread or concurrent move out.
    pub fn delete_section(&self, id: &str) -> Result<()> {
        self.require_section(id)?;
        self.tombstone(kinds::SECTION, id)?;
        self.tombstone(kinds::SECTION_ORDER, id)
    }

    /// Simple pins sort by their signed stamp until explicitly reordered.
    /// An unchanged flag must not change that order or overwrite an offline pin.
    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<()> {
        if self.find(kinds::PIN, id)?.unwrap_or(false) != pinned {
            self.write(kinds::PIN, id, &pinned)?;
        }
        Ok(())
    }

    /// Place an existing, authorized thread by its next visible neighbor.
    /// All writes share the same transaction as the request receipt.
    pub fn place_thread(&self, id: &str, placement: Placement) -> Result<()> {
        if self.find(kinds::ORGANIZATION, id)?.unwrap_or(false) {
            return Err(Error::conflict(
                "stale_placement",
                "Restore this conversation before moving it",
            ));
        }
        match placement {
            Placement::Pinned { before_thread_id } => {
                place(
                    self.pins()?,
                    id,
                    before_thread_id.as_deref(),
                    |key, position| self.write(kinds::PIN_ORDER, key, &position),
                )?;
                self.set_pinned(id, true)
            }
            Placement::Section {
                section_id,
                before_thread_id,
            } => {
                self.require_section(&section_id)?;
                let rows = self
                    .members(Some(&section_id))?
                    .remove(&section_id)
                    .unwrap_or_default();
                // Re-spacing a crowded list must never move a neighbor back
                // from a section it joined on another device while offline.
                place(rows, id, before_thread_id.as_deref(), |key, position| {
                    self.write(kinds::MEMBER_ORDER, key, &position)
                })?;
                if self.find(kinds::SECTION_MEMBER, id)?.as_ref() != Some(&section_id) {
                    self.write(kinds::SECTION_MEMBER, id, &section_id)?;
                }
                self.set_pinned(id, false)
            }
            Placement::Default {} => {
                if self.find(kinds::SECTION_MEMBER, id)?.is_some() {
                    self.tombstone(kinds::SECTION_MEMBER, id)?;
                }
                self.set_pinned(id, false)
            }
        }
    }
}
