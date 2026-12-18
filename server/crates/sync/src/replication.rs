//! Bidirectional sync. Each cursor is in the *other* device's local sequence.
//! A newer roster invalidates both directions before either exports records.

use crate::{Error, Group, Request, Result, Signed};

/// Minimal view of a store's signed batch. Record authentication, byte limits
/// and merge policy stay in the store, in the caller's transaction.
pub trait Page {
    /// Last examined sequence, including rows filtered out of this page.
    fn through(&self) -> i64;

    /// Whether the sender has another page after this one.
    fn more(&self) -> bool;

    /// Check that all records fit in distinct sequence slots after `after`.
    /// Only an empty terminal page can leave the cursor unchanged.
    fn continues_from(&self, after: i64) -> bool;
}

/// Action authorized for an incoming pull.
pub enum PullPlan {
    /// The peer is behind. Send this document without exporting any records.
    Members(Signed),
    /// Both peers now agree. Install a changed group and reset both cursors
    /// before reading the reverse cursor or exporting any records.
    Page {
        /// Authority for this exchange.
        group: Group,
        /// Whether the caller must install the new group.
        changed: bool,
    },
}

impl Group {
    /// Begin a pull to an active device using its last committed cursor.
    pub fn pull<B, C>(self, peer: &str, after: i64) -> Result<Request<B, C>> {
        self.authorize(peer)?;
        Ok(Request::Pull {
            membership: self.signed,
            after,
        })
    }

    /// Decide whether to export, install membership first, or send a newer
    /// roster. A stale document cannot authorize its sender.
    pub fn plan_pull(self, peer: &str, membership: Signed) -> Result<PullPlan> {
        if membership.roster.generation > self.generation() {
            return Ok(PullPlan::Page {
                group: self.refresh(peer, membership)?,
                changed: true,
            });
        }
        self.authorize(peer)?;
        if self.signed.signature != membership.signature {
            return Ok(PullPlan::Members(self.signed));
        }
        // A copied signature does not authenticate a different roster. The
        // local bytes are already verified, so compare the ordered contents.
        if self.signed.roster != membership.roster {
            return Err(Error::Forbidden);
        }
        Ok(PullPlan::Page {
            group: self,
            changed: false,
        })
    }

    /// A membership reply must move forward under the pinned founder, include
    /// both endpoints and preserve all previously learned revocations.
    pub fn refresh(self, peer: &str, membership: Signed) -> Result<Self> {
        if membership.roster.generation <= self.generation() {
            self.authorize(peer)?;
            return Err(Error::StaleGroup);
        }
        membership.verify(self.founder())?;
        let next = Self {
            local: self.local,
            signed: membership,
        };
        next.authorize(peer)?;
        if !self.signed.roster.removed.is_subset(next.removed()) {
            return Err(Error::StaleGroup);
        }
        next.authorize(&next.local)?;
        Ok(next)
    }

    /// Recheck a round against the latest committed roster after network I/O.
    pub fn check_generation(&self, peer: &str, generation: u64) -> Result<()> {
        self.authorize(peer)?;
        if self.generation() != generation {
            return Err(Error::StaleGroup);
        }
        Ok(())
    }

    /// Admit a pull response or incoming push against the current peer cursor.
    /// Persist the returned advance only if the store accepts the whole page.
    pub fn receive(
        &self,
        peer: &str,
        generation: u64,
        cursor: i64,
        after: i64,
        batch: &impl Page,
    ) -> Result<Option<i64>> {
        self.check_generation(peer, generation)?;
        if cursor != after || !batch.continues_from(after) {
            return Err(Error::StaleGroup);
        }
        let through = batch.through();
        Ok((through > after).then_some(through))
    }
}

/// Network work to perform after the caller's transaction commits.
pub struct Progress<B, C> {
    /// Repeat the pull after any pending push succeeds.
    pub more: bool,
    /// Send an advancing reverse page, including advances over private rows.
    pub push: Option<Request<B, C>>,
}

impl<B: Page, C> Progress<B, C> {
    /// Restart from fresh cursors after accepting a newer membership reply.
    pub fn restart() -> Self {
        Self {
            more: true,
            push: None,
        }
    }

    /// Use the reverse cursor from a pull reply and a fresh export to decide
    /// whether to push and whether either side still has work.
    pub fn after_page(generation: u64, after: i64, peer_has_more: bool, outgoing: B) -> Self {
        let more = peer_has_more || outgoing.more();
        let push = (outgoing.through() > after).then_some(Request::Push {
            generation,
            after,
            batch: outgoing,
        });
        Self { more, push }
    }
}
