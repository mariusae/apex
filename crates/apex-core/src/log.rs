//! The log store: one in-memory log per shard, plus the lease table that
//! fences appends. This is the server's authority; the metalog entries it
//! appends are how lease decisions become visible to everyone.

use std::collections::BTreeMap;

use crate::entry::*;
use crate::ids::*;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LogError {
    #[error("{shard}: fenced: lease is held by {holder} at epoch {epoch}")]
    Fenced { shard: Shard, holder: AttachmentId, epoch: Epoch },
    #[error("{0}: no such shard")]
    NoShard(Shard),
    #[error("{0}: shard already exists")]
    ShardExists(Shard),
    #[error("{shard}: op does not fit")]
    WrongShard { shard: Shard },
    #[error("{shard}: pinned; its lease cannot move")]
    Pinned { shard: Shard },
    #[error("{shard}: lease not released by {holder}")]
    NotReleased { shard: Shard, holder: AttachmentId },
    #[error("{shard}: held: the link to the session is not up, and nothing is sequenced here until it is")]
    Held { shard: Shard },
}

#[derive(Debug, Clone, Default)]
struct ShardLog {
    /// `entries[i].seq == base + 1 + i`.
    entries: Vec<Entry>,
    base: Seq,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeaseState {
    pub holder: AttachmentId,
    pub epoch: Epoch,
    pub released: Option<Seq>,
}

/// What a mirror log tells its owner when shards come and go, so the
/// request reaches the server ahead of the entries that follow it.
pub trait MirrorHook {
    fn create_shard(&mut self, shard: Shard, creator: AttachmentId);
    fn delete_shard(&mut self, shard: Shard);
}

/// The in-memory log store of one session. On the server it is the
/// authority; on a client it is a *mirror* (see [`Log::mirror`]) that
/// assigns the same sequence numbers the server will store, so the client
/// leads without waiting.
pub struct Log {
    shards: BTreeMap<Shard, ShardLog>,
    leases: BTreeMap<Shard, LeaseState>,
    next_attachment: u64,
    next_rule: u64,
    /// Set on a mirror: metalog entries come from the server, not from here.
    hook: Option<Box<dyn MirrorHook + Send>>,
    /// Nothing is sequenced here for now (`hold`).
    held: bool,
}

impl std::fmt::Debug for Log {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Log").field("shards", &self.shards.len()).field("mirror", &self.hook.is_some()).finish()
    }
}

impl Default for Log {
    fn default() -> Self {
        Self::new()
    }
}

impl Log {
    /// A new session's store, with its metalog initialised and an
    /// identity minted.
    pub fn new() -> Log {
        Log::with_id(&new_session_id())
    }

    /// `new`, with the identity given.
    pub fn with_id(id: &str) -> Log {
        let mut log = Log { shards: BTreeMap::new(), leases: BTreeMap::new(), next_attachment: 1, next_rule: 1, hook: None, held: false };
        log.shards.insert(Shard::Meta, ShardLog::default());
        log.leases.insert(Shard::Meta, LeaseState { holder: SERVER, epoch: 0, released: None });
        log.push_meta(MetaOp::Init);
        log.push_meta(MetaOp::Identity { id: id.to_string() });
        log
    }

    /// The session's identity, as its metalog recorded it.
    pub fn id(&self) -> Option<String> {
        self.shards.get(&Shard::Meta)?.entries.iter().find_map(|e| match &e.op {
            Op::Meta(MetaOp::Identity { id }) => Some(id.clone()),
            _ => None,
        })
    }

    /// Give the session its label (at creation, and on a rename).
    pub fn set_label(&mut self, label: &str) -> Entry {
        self.push_meta(MetaOp::Label { label: label.to_string() })
    }

    /// A client's mirror of a session, from a snapshot of its state: every
    /// shard the state knows starts at its applied sequence, and leases are
    /// as the metalog recorded them. `hook` forwards shard creation and
    /// deletion to the server.
    pub fn mirror(state: &crate::state::State, hook: Box<dyn MirrorHook + Send>) -> Log {
        let next_rule = state.meta.rules.keys().map(|r| r.0 + 1).max().unwrap_or(1);
        let mut log = Log { shards: BTreeMap::new(), leases: BTreeMap::new(), next_attachment: 1, next_rule, hook: Some(hook), held: false };
        for (shard, seq) in &state.applied {
            log.shards.insert(*shard, ShardLog { entries: Vec::new(), base: *seq });
        }
        for shard in &state.meta.shards {
            log.shards.entry(*shard).or_default();
        }
        log.shards.entry(Shard::Meta).or_default();
        for (shard, l) in &state.meta.leases {
            log.leases.insert(*shard, LeaseState { holder: l.holder, epoch: l.epoch, released: l.released });
        }
        log.leases.entry(Shard::Meta).or_insert(LeaseState { holder: SERVER, epoch: 0, released: None });
        log
    }

    pub fn is_mirror(&self) -> bool {
        self.hook.is_some()
    }

    /// Hold the log, or let it go: while it is held nothing is sequenced
    /// here -- `append` and the making and deleting of shards are refused
    /// (`LogError::Held`) -- though what was sequenced elsewhere is still
    /// taken (`append_entry`). A client holds its mirror while its link
    /// is not up: what it sequenced then could not reach the daemon, and
    /// would be lost with the replica when the link is made again. So it
    /// is refused where it would be made, as a fenced client's is.
    pub fn hold(&mut self, held: bool) {
        self.held = held;
    }

    pub fn held(&self) -> bool {
        self.held
    }

    /// Accept an entry sequenced elsewhere (the server's, on a mirror; a
    /// leader client's, on the server). Fenced and sequence-checked.
    /// Metalog entries also update the lease table.
    pub fn append_entry(&mut self, shard: Shard, e: Entry) -> Result<(), LogError> {
        if !e.op.fits(shard) {
            return Err(LogError::WrongShard { shard });
        }
        if let Op::Meta(m) = &e.op {
            self.note_meta(m);
        }
        let lease = self.leases.get(&shard).copied().ok_or(LogError::NoShard(shard))?;
        if shard != Shard::Meta && (lease.holder != e.attachment || lease.epoch != e.epoch) {
            return Err(LogError::Fenced { shard, holder: lease.holder, epoch: lease.epoch });
        }
        let sl = self.shards.get_mut(&shard).ok_or(LogError::NoShard(shard))?;
        let expect = sl.base + sl.entries.len() as Seq + 1;
        if e.seq != expect {
            return Err(LogError::Fenced { shard, holder: lease.holder, epoch: lease.epoch });
        }
        sl.entries.push(e);
        Ok(())
    }

    /// Keep the lease table in step with metalog entries received from the
    /// authority.
    fn note_meta(&mut self, m: &MetaOp) {
        match m {
            MetaOp::ShardNew { shard } => {
                self.shards.entry(*shard).or_default();
                self.leases.entry(*shard).or_insert(LeaseState { holder: SERVER, epoch: 0, released: None });
            }
            MetaOp::ShardDel { shard } => {
                self.shards.remove(shard);
                self.leases.remove(shard);
            }
            MetaOp::LeaseGrant { shard, to, epoch, .. } => {
                self.shards.entry(*shard).or_default();
                self.leases.insert(*shard, LeaseState { holder: *to, epoch: *epoch, released: None });
            }
            MetaOp::LeaseReclaim { shard, epoch, .. } => {
                self.leases.insert(*shard, LeaseState { holder: SERVER, epoch: *epoch, released: None });
            }
            MetaOp::LeaseRelease { shard, seq, .. } => {
                if let Some(l) = self.leases.get_mut(shard) {
                    l.released = Some(*seq);
                }
            }
            _ => {}
        }
    }

    fn push_meta(&mut self, op: MetaOp) -> Entry {
        let sl = self.shards.get_mut(&Shard::Meta).expect("meta exists");
        let seq = sl.base + sl.entries.len() as Seq + 1;
        let e = Entry { seq, attachment: SERVER, epoch: 0, op: Op::Meta(op) };
        sl.entries.push(e.clone());
        e
    }

    pub fn shards(&self) -> impl Iterator<Item = Shard> + '_ {
        self.shards.keys().copied()
    }

    pub fn has(&self, shard: Shard) -> bool {
        self.shards.contains_key(&shard)
    }

    pub fn lease(&self, shard: Shard) -> Option<LeaseState> {
        self.leases.get(&shard).copied()
    }

    pub fn last_seq(&self, shard: Shard) -> Seq {
        self.shards.get(&shard).map(|s| s.base + s.entries.len() as Seq).unwrap_or(0)
    }

    /// Entries of `shard` with sequence greater than `after`.
    pub fn since(&self, shard: Shard, after: Seq) -> &[Entry] {
        match self.shards.get(&shard) {
            Some(s) => {
                let skip = after.saturating_sub(s.base) as usize;
                &s.entries[skip.min(s.entries.len())..]
            }
            None => &[],
        }
    }

    /// Append an entry as `attachment` at `epoch`; fenced against the lease.
    pub fn append(&mut self, shard: Shard, attachment: AttachmentId, epoch: Epoch, op: Op) -> Result<Entry, LogError> {
        if !op.fits(shard) {
            return Err(LogError::WrongShard { shard });
        }
        if self.held {
            return Err(LogError::Held { shard });
        }
        let lease = self.leases.get(&shard).copied().ok_or(LogError::NoShard(shard))?;
        if lease.holder != attachment || lease.epoch != epoch || lease.released.is_some() {
            return Err(LogError::Fenced { shard, holder: lease.holder, epoch: lease.epoch });
        }
        let sl = self.shards.get_mut(&shard).ok_or(LogError::NoShard(shard))?;
        let seq = sl.base + sl.entries.len() as Seq + 1;
        let e = Entry { seq, attachment, epoch, op };
        sl.entries.push(e.clone());
        Ok(e)
    }

    /// Create a shard. Leasable shards go to their creator at epoch 1;
    /// pinned shards stay with the server. Returns the metalog entries.
    pub fn create_shard(&mut self, shard: Shard, creator: AttachmentId) -> Result<Vec<Entry>, LogError> {
        if self.shards.contains_key(&shard) {
            return Err(LogError::ShardExists(shard));
        }
        if self.held {
            return Err(LogError::Held { shard });
        }
        self.shards.insert(shard, ShardLog::default());
        if let Some(hook) = self.hook.as_mut() {
            // a mirror: the server sequences the metalog; we assume the
            // grant it will make (creator, epoch 1) and carry on
            let epoch = if shard.is_pinned() || creator == SERVER { 0 } else { 1 };
            let holder = if epoch == 0 { SERVER } else { creator };
            self.leases.insert(shard, LeaseState { holder, epoch, released: None });
            hook.create_shard(shard, creator);
            return Ok(Vec::new());
        }
        self.leases.insert(shard, LeaseState { holder: SERVER, epoch: 0, released: None });
        let mut out = vec![self.push_meta(MetaOp::ShardNew { shard })];
        if !shard.is_pinned() && creator != SERVER {
            out.push(self.grant_unchecked(shard, creator, 0));
        }
        Ok(out)
    }

    pub fn delete_shard(&mut self, shard: Shard) -> Result<Option<Entry>, LogError> {
        if shard == Shard::Meta {
            return Err(LogError::Pinned { shard });
        }
        if self.held {
            return Err(LogError::Held { shard });
        }
        self.shards.remove(&shard).ok_or(LogError::NoShard(shard))?;
        self.leases.remove(&shard);
        if let Some(hook) = self.hook.as_mut() {
            hook.delete_shard(shard);
            return Ok(None);
        }
        Ok(Some(self.push_meta(MetaOp::ShardDel { shard })))
    }

    /// Leases held by `attachment` (the fencing authority's view).
    pub fn held_by(&self, attachment: AttachmentId) -> BTreeMap<Shard, Epoch> {
        self.leases
            .iter()
            .filter(|(_, l)| l.holder == attachment && l.released.is_none())
            .map(|(s, l)| (*s, l.epoch))
            .collect()
    }

    /// Register an attachment.
    pub fn attach(&mut self, kind: AttachmentKind, name: &str) -> (AttachmentId, Entry) {
        let id = AttachmentId(self.next_attachment);
        self.next_attachment += 1;
        let e = self.push_meta(MetaOp::Attach { attachment: id, kind, name: name.to_string() });
        (id, e)
    }

    pub fn detach(&mut self, attachment: AttachmentId) -> Entry {
        self.push_meta(MetaOp::Detach { attachment })
    }

    /// Install a plumbing rule, owned by `attachment` (`SERVER`: the
    /// session's own, until removed).
    pub fn install_rule(&mut self, attachment: AttachmentId, priority: i32, rule: PlumbRule) -> (RuleId, Entry) {
        let id = RuleId(self.next_rule);
        self.next_rule += 1;
        let e = self.push_meta(MetaOp::PlumbRuleInstall { id, attachment, priority, rule });
        (id, e)
    }

    pub fn remove_rule(&mut self, id: RuleId) -> Entry {
        self.push_meta(MetaOp::PlumbRuleRemove { id })
    }

    /// Record a setting of `owner`'s (`SERVER`: the session's).
    pub fn set(&mut self, owner: AttachmentId, key: &str, value: &str) -> Entry {
        self.push_meta(MetaOp::Set { owner, key: key.to_string(), value: value.to_string() })
    }

    pub fn unset(&mut self, owner: AttachmentId, key: &str) -> Entry {
        self.push_meta(MetaOp::Unset { owner, key: key.to_string() })
    }

    /// Append to the metalog: the server's own record of the session (a
    /// process started or ended).
    pub fn meta(&mut self, op: MetaOp) -> Entry {
        self.push_meta(op)
    }

    /// Raise a notification on `window`, on `attachment`'s behalf.
    pub fn notify(&mut self, attachment: AttachmentId, window: WindowId) -> Entry {
        self.push_meta(MetaOp::Notify { attachment, window })
    }

    /// Lower `window`'s notification.
    pub fn unnotify(&mut self, window: WindowId) -> Entry {
        self.push_meta(MetaOp::Unnotify { window })
    }

    /// Ask the holder of `shard` to hand over to `to`.
    pub fn request(&mut self, shard: Shard, to: AttachmentId) -> Result<Entry, LogError> {
        if shard.is_pinned() {
            return Err(LogError::Pinned { shard });
        }
        if !self.leases.contains_key(&shard) {
            return Err(LogError::NoShard(shard));
        }
        Ok(self.push_meta(MetaOp::LeaseRequest { shard, to }))
    }

    /// The holder has flushed everything up to `seq` and lets go.
    pub fn release(&mut self, shard: Shard, from: AttachmentId, seq: Seq) -> Result<Entry, LogError> {
        let l = self.leases.get_mut(&shard).ok_or(LogError::NoShard(shard))?;
        if l.holder != from {
            return Err(LogError::Fenced { shard, holder: l.holder, epoch: l.epoch });
        }
        l.released = Some(seq);
        Ok(self.push_meta(MetaOp::LeaseRelease { shard, from, seq }))
    }

    /// Grant the lease to `to`. Allowed when the server holds it or the
    /// holder has released; otherwise the holder must release or be
    /// reclaimed first.
    pub fn grant(&mut self, shard: Shard, to: AttachmentId) -> Result<Entry, LogError> {
        if shard.is_pinned() {
            return Err(LogError::Pinned { shard });
        }
        let l = self.leases.get(&shard).copied().ok_or(LogError::NoShard(shard))?;
        if l.holder != SERVER && l.released.is_none() {
            return Err(LogError::NotReleased { shard, holder: l.holder });
        }
        Ok(self.grant_unchecked(shard, to, l.epoch))
    }

    fn grant_unchecked(&mut self, shard: Shard, to: AttachmentId, epoch: Epoch) -> Entry {
        let seq = self.last_seq(shard);
        let epoch = epoch + 1;
        self.leases.insert(shard, LeaseState { holder: to, epoch, released: None });
        self.push_meta(MetaOp::LeaseGrant { shard, to, epoch, seq })
    }

    /// Take the lease back from a holder that did not answer. The old epoch
    /// is dead from here; the shard is the server's until granted again.
    pub fn reclaim(&mut self, shard: Shard) -> Result<Entry, LogError> {
        if shard.is_pinned() {
            return Err(LogError::Pinned { shard });
        }
        let l = self.leases.get(&shard).copied().ok_or(LogError::NoShard(shard))?;
        let seq = self.last_seq(shard);
        let epoch = l.epoch + 1;
        self.leases.insert(shard, LeaseState { holder: SERVER, epoch, released: None });
        Ok(self.push_meta(MetaOp::LeaseReclaim { shard, from: l.holder, epoch, seq }))
    }

    /// Forget entries up to and including `upto` (a snapshot covers them).
    pub fn compact(&mut self, shard: Shard, upto: Seq) {
        if let Some(sl) = self.shards.get_mut(&shard) {
            if upto > sl.base {
                let n = ((upto - sl.base) as usize).min(sl.entries.len());
                sl.entries.drain(..n);
                sl.base += n as Seq;
            }
        }
    }

    /// Total entries held, for tests and metrics.
    pub fn len(&self) -> usize {
        self.shards.values().map(|s| s.entries.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A fresh session identity: a random UUID, in its usual spelling.
pub fn new_session_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
