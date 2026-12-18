//! A history operation always makes a new thread. Only a retry submits work.
//! Copy ordinary signed records so the result replicates and remains readable
//! by itself. The source, including any discarded suffix, stays intact.
use crate::{
    Change,
    api::Call,
    db::Db,
    error::{Error, Result},
    now,
    threads::{busy, check_prompt, require_owner},
    uid,
};
use lil_code_protocol::{
    BranchKind, ForkThread, HistoryOrigin, HistoryReceipt, Item, Patch, Project, ProviderContext,
    RetryTurn, RewindThread, Thread, Turn,
};
use std::collections::HashMap;

impl Call<'_> {
    pub(crate) fn retry_turn(&mut self, p: RetryTurn) -> Result<HistoryReceipt> {
        self.branch(
            BranchKind::Retry,
            p.thread_id,
            p.turn_id,
            p.expected_head_turn_id,
        )
    }

    pub(crate) fn fork_thread(&mut self, p: ForkThread) -> Result<HistoryReceipt> {
        self.branch(
            BranchKind::Fork,
            p.thread_id,
            p.turn_id,
            p.expected_head_turn_id,
        )
    }

    pub(crate) fn rewind_thread(&mut self, p: RewindThread) -> Result<HistoryReceipt> {
        self.branch(
            BranchKind::Rewind,
            p.thread_id,
            p.turn_id,
            p.expected_head_turn_id,
        )
    }

    fn branch(
        &mut self,
        operation: BranchKind,
        thread_id: String,
        turn_id: String,
        expected_head: Option<String>,
    ) -> Result<HistoryReceipt> {
        let source = self.thread(&thread_id)?;
        if super::delegation::is_child(self.db, &source.thread_id)? {
            return Err(super::delegation::single_turn());
        }
        if source.imported.is_some() {
            return Err(Error::conflict(
                "history_only",
                "Imported sessions are read-only",
            ));
        }
        require_owner(self.db, &source)?;
        super::queue::scope(self.db, self.grant, &source)?;
        if source.status.active() {
            return Err(busy());
        }
        if operation == BranchKind::Rewind {
            // A paused queue belongs to this exact thread and cannot move
            // with a rewind or silently disappear into the archive.
            super::queue::ensure_empty(self.db, &source.thread_id)?;
        }
        if expected_head.is_some_and(|head| head != source.turn_id) {
            return Err(Error::conflict(
                "stale_turn",
                "The source thread has advanced",
            ));
        }
        self.db.get::<Project>("project", &source.project_id)?;
        let selected: Turn = self.db.get("turn", &turn_id)?;
        if selected.thread_id != thread_id
            || selected.owner_id != source.owner_id
            || selected.turn_id != turn_id
        {
            return Err(Error::missing());
        }
        if selected.status.active() || selected.number == 0 {
            return Err(incomplete());
        }
        let retry = operation == BranchKind::Retry;
        let origin = HistoryOrigin {
            operation,
            source_thread_id: thread_id,
            source_turn_id: turn_id,
            inherited_turns: selected.number - u64::from(retry),
            provider_context: ProviderContext::Fresh,
            files_restored: false,
        };
        let branch = Thread {
            thread_id: uid(),
            turn_id: uid(),
            origin: Some(origin.clone()),
            status: selected.status,
            updated_at: now(),
            path: None,
            pinned: false,
            archived: false,
            ..source.clone()
        };
        // Keep checkout identities and the choice of sign-in method. Never copy provider
        // sessions, approvals, decisions, private homes or other live state.
        self.db.conn.execute(
            "INSERT INTO private(kind,id,body)
             SELECT kind,?1,body FROM private WHERE id=?2
             AND kind IN ('source','checkout','checkoutIdentity','nativeSession')",
            [&branch.thread_id, &source.thread_id],
        )?;
        if retry {
            let original = original_prompt(self.db, &source, &selected)?;
            check_prompt(&original.text)?;
            let ids = original
                .attachments
                .into_iter()
                .map(|a| a.attachment_id)
                .collect();
            // The normal start path checks grants, account, project trust,
            // checkout identity and writer limits. Its worker runs only after
            // the prefix and idempotency receipt commit in this transaction.
            self.begin(branch.clone(), original.text, ids, selected.number)?;
        }
        copy_prefix(self.db, &source, &branch, &origin)?;
        if !retry {
            self.db.put("thread", &branch.thread_id, &branch)?;
            if operation == BranchKind::Rewind {
                self.db.put("organization", &source.thread_id, &true)?;
            }
            self.changed = Some(Change::Project(source.project_id));
        }
        Ok(HistoryReceipt {
            thread_id: branch.thread_id,
            turn_id: branch.turn_id,
            origin,
        })
    }
}

fn incomplete() -> Error {
    Error::conflict("incomplete_history", "The selected history is incomplete")
}

fn original_prompt(db: &Db, source: &Thread, selected: &Turn) -> Result<Item> {
    db.page(source, Some(selected.number + 1), 1)?
        .items
        .into_iter()
        .next()
        .filter(|i| i.turn_id == selected.turn_id && i.role == "user" && i.position == 1)
        .ok_or_else(incomplete)
}

// Page through complete turns instead of collecting a potentially large
// transcript in memory. New IDs keep the source and branch fences independent.
fn copy_prefix(db: &Db, source: &Thread, branch: &Thread, origin: &HistoryOrigin) -> Result<()> {
    let mut remaining = origin.inherited_turns;
    while remaining > 0 {
        let page = db.page(source, Some(remaining + 1), 32)?;
        if page.turns.is_empty() {
            return Err(incomplete());
        }
        let mut ids = HashMap::new();
        for mut turn in page.turns.into_iter().rev() {
            if turn.status.active() || turn.number != remaining {
                return Err(incomplete());
            }
            let old = turn.turn_id;
            turn.turn_id =
                if remaining == origin.inherited_turns && origin.operation != BranchKind::Retry {
                    if old != origin.source_turn_id {
                        return Err(incomplete());
                    }
                    branch.turn_id.clone()
                } else {
                    uid()
                };
            turn.thread_id.clone_from(&branch.thread_id);
            db.put("turn", &turn.turn_id, &turn)?;
            match db.get::<super::interaction::History>("interaction", &old) {
                Ok(mut log) => {
                    if log.thread_id != source.thread_id
                        || log.turn_id != old
                        || log.owner_id != source.owner_id
                    {
                        return Err(incomplete());
                    }
                    log.thread_id.clone_from(&branch.thread_id);
                    log.turn_id.clone_from(&turn.turn_id);
                    log.validate()?;
                    db.put("interaction", &turn.turn_id, &log)?;
                }
                Err(e) if e.code == "not_found" => {}
                Err(e) => return Err(e),
            }
            match db.get::<Patch>("patch", &old) {
                Ok(mut patch) => {
                    if patch.thread_id != source.thread_id
                        || patch.owner_id != source.owner_id
                        || patch.turn_id != old
                    {
                        return Err(incomplete());
                    }
                    patch.thread_id.clone_from(&branch.thread_id);
                    patch.turn_id.clone_from(&turn.turn_id);
                    db.put("patch", &patch.turn_id, &patch)?;
                }
                // An interrupted turn can legitimately have no saved review.
                Err(e) if e.code == "not_found" => {}
                Err(e) => return Err(e),
            }
            ids.insert(old, turn.turn_id);
            remaining -= 1;
        }
        for mut item in page.items {
            item.thread_id.clone_from(&branch.thread_id);
            item.turn_id = ids.get(&item.turn_id).ok_or_else(incomplete)?.clone();
            item.item_id = uid();
            db.put("item", &item.item_id, &item)?;
        }
    }
    Ok(())
}
