//! The 16-client slot table, owner binding, generation and video-channel state.
//!
//! Ported from `NVGspIsolation615.inc` (`nativeClient615`, `nativeClient615Close`,
//! `nativeClient615CallerMemory`) and the slot fields of `NVGspControl.hpp`.
//!
//! Invariants the source enforces and this module keeps:
//!
//! * one slot per connection; `create` from a connection that already owns a
//!   slot answers `kIOReturnBusy`;
//! * a slot is reused only when its client was torn down *and verified*
//!   (`stage 13`, `status 0`) and its caller buffer (if any) was released when
//!   that connection closed — hence `buffer_live` is a separate flag that
//!   survives the GR-state reset;
//! * the owner is claimed before the unlocked transaction and rolled back only
//!   when the client never became live or never reached the GPU;
//! * a caller-buffer slot stays pinned when teardown fails (`orphaned`), which
//!   is exactly `nativeClient615Close`'s `client615Owners_[k] != owner` test.

use crate::Return;
use crate::stage::Stage;

/// `nvgsp::kClientSlots615`: one owned client per process, sixteen at once.
pub const CLIENT_SLOTS: usize = 16;

/// Opaque connection identity. The C++ keys slots by `const void *owner`
/// (the `IOAccelNVGspUserClient` instance); callers pass any stable id.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub struct ConnId(pub u64);

/// `operation == 0` (plain) or `operation == 3` (caller buffer) creation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClientKind {
    /// GR client in the owned VAS; no caller window.
    Plain,
    /// GR client plus the 64 KiB caller buffer and its 16 GiB VA window.
    UserBuffer,
}

/// The experiment flags `nativeIsolation615` stores before `runClientGr615(0)`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ClientMode {
    /// Every GR buffer, globals included, gets client-owned backing.
    pub local_globals: bool,
    /// Client TSG/channel use root's VAS (bisection only).
    pub same_vas: bool,
    /// Load the context without a LAUNCH (no NAK needed).
    pub touch_only: bool,
    /// Async context share inside root's TSG.
    pub subcontext: bool,
    /// The shader stores into a page the client VAS leaves unmapped.
    pub negative: bool,
    /// The client VAS is externally owned with a driver page tree.
    pub external: bool,
}

impl ClientMode {
    /// Flags selected by isolation operation 8..=13. Other operations return
    /// the default mode and are not client creates.
    pub const fn for_operation(operation: u8) -> ClientMode {
        match operation {
            8 => ClientMode {
                local_globals: true,
                ..ClientMode::none()
            },
            9 => ClientMode {
                same_vas: true,
                ..ClientMode::none()
            },
            10 => ClientMode {
                touch_only: true,
                ..ClientMode::none()
            },
            11 => ClientMode {
                subcontext: true,
                ..ClientMode::none()
            },
            12 => ClientMode {
                negative: true,
                external: true,
                ..ClientMode::none()
            },
            13 => ClientMode {
                external: true,
                ..ClientMode::none()
            },
            _ => ClientMode::none(),
        }
    }

    /// No experiment flags.
    pub const fn none() -> ClientMode {
        ClientMode {
            local_globals: false,
            same_vas: false,
            touch_only: false,
            subcontext: false,
            negative: false,
            external: false,
        }
    }
}

/// A static video engine description (`NVGspVideo.hpp` `videoEngine`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VideoEngine {
    /// `VideoEngineIndex` / the user client's `engine` argument.
    pub index: u32,
    /// Short name used in properties.
    pub name: &'static str,
    /// `NV2080_ENGINE_TYPE_*`.
    pub engine_type: u32,
    /// Ada object class.
    pub obj_class: u32,
    /// CPU-RM chosen channel id.
    pub chid: u32,
}

const VIDEO_ENGINES: [VideoEngine; 3] = [
    VideoEngine {
        index: 0,
        name: "nvdec0",
        engine_type: 0x13,
        obj_class: 0xc9b0,
        chid: 5,
    },
    VideoEngine {
        index: 1,
        name: "nvenc0",
        engine_type: 0x1b,
        obj_class: 0xc9b7,
        chid: 6,
    },
    VideoEngine {
        index: 2,
        name: "ofa0",
        engine_type: 0x33,
        obj_class: 0xc9fa,
        chid: 7,
    },
];

/// `nvgsp::videoEngine(index)`; `None` for indices above OFA0.
pub const fn video_engine(index: u32) -> Option<&'static VideoEngine> {
    if index < VIDEO_ENGINES.len() as u32 {
        Some(&VIDEO_ENGINES[index as usize])
    } else {
        None
    }
}

/// Per-client NVDEC0/NVENC0 channel (0.180.191/0.180.207).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct VideoChannel {
    /// RM handles exist and were not refused.
    pub opened: bool,
    /// `VideoEngineIndex` fixed by the first open/submit.
    pub engine: u32,
    /// `a06f0103` schedule-on succeeded.
    pub scheduled: bool,
    /// An RC killed only this channel; teardown skips schedule-off.
    pub faulted: bool,
    /// `c36f0108` work-submit token; low 16 bits are the channel id.
    pub token: u32,
    /// GPFIFO put, modulo 256.
    pub put: u32,
    /// Caller pushbuffer VA and length in dwords (submit only).
    pub pb_va: u64,
    pub pb_words: u32,
    /// `nvdecStage` 1-7, independent of `g.stage`.
    pub stage: u32,
    pub status: u32,
    /// `used | first << 8` promote-variant evidence.
    pub promote: u32,
}

/// One `ClientGrState615` slot as far as the pure state machine is concerned.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ClientSlot {
    /// `client615Owners_[k]`.
    pub owner: Option<ConnId>,
    /// `client615BufferOwners_[k]`; released only when that connection closes.
    pub buffer_owner: Option<ConnId>,
    /// `g.userBuffer`: this client owns the caller window.
    pub user_buffer: bool,
    /// `nativeUserDatas_[k].size() != 0`: caller buffer still mapped.
    /// Survives the GR-state reset; blocks slot reuse until close.
    pub buffer_live: bool,
    /// `g.attempted`: reached `runClientGr615` at least once.
    pub attempted: bool,
    /// `g.tornDown`: teardown started.
    pub torn_down: bool,
    /// `g.live`: setup succeeded and teardown has not started.
    pub live: bool,
    /// `g.scheduled`: the client GR channel is scheduled.
    pub gr_scheduled: bool,
    /// `g.fence`: the last observed HOST fence (0 before the first submission).
    pub gr_fence: u32,
    /// `g.passed`: the last transaction succeeded.
    pub passed: bool,
    /// `g.cancelled`: a verified replayable-fault cancel completed.
    pub cancelled: bool,
    /// `g.cancelChannel`: the phase-2 maintenance channel exists.
    pub cancel_channel: bool,
    /// `g.stage` (see [`Stage`]).
    pub stage: Stage,
    /// `g.status`: first concrete `IOReturn`/NV status of a failure.
    pub status: u32,
    /// Setup mode flags.
    pub mode: ClientMode,
    /// `g.userVa`, `g.userNextVa` (caller window bounds; 0 when absent).
    pub user_va: u64,
    pub user_next_va: u64,
    /// Optional video channel in this client's VAS.
    pub video: VideoChannel,
}

impl ClientSlot {
    /// An unused slot.
    pub const fn empty() -> ClientSlot {
        ClientSlot {
            owner: None,
            buffer_owner: None,
            user_buffer: false,
            buffer_live: false,
            attempted: false,
            torn_down: false,
            live: false,
            gr_scheduled: false,
            gr_fence: 0,
            passed: false,
            cancelled: false,
            cancel_channel: false,
            stage: Stage::Idle,
            status: 0,
            mode: ClientMode::none(),
            user_va: 0,
            user_next_va: 0,
            video: VideoChannel {
                opened: false,
                engine: 0,
                scheduled: false,
                faulted: false,
                token: 0,
                put: 0,
                pb_va: 0,
                pb_words: 0,
                stage: 0,
                status: 0,
                promote: 0,
            },
        }
    }

    /// The source clears the whole `ClientGrState615` (`bzero(&q)`) but keeps
    /// `nativeUserDatas_[k]`, so `buffer_live` survives.
    pub fn clear_gr(&mut self) {
        let buffer_live = self.buffer_live;
        let buffer_owner = self.buffer_owner;
        *self = ClientSlot::empty();
        self.buffer_live = buffer_live;
        self.buffer_owner = buffer_owner;
    }

    /// The exact reuse predicate: a verified teardown of an unbusy slot.
    pub const fn reusable(&self, busy_slot: Option<usize>, index: usize) -> bool {
        self.attempted
            && self.torn_down
            && matches!(self.stage, Stage::TeardownComplete)
            && self.status == 0
            && !self.live
            && !matches!(busy_slot, Some(slot) if slot == index)
    }

    /// The second half of the scan: no client state and no caller buffer.
    pub const fn available_for_new(&self) -> bool {
        !self.attempted && !self.buffer_live
    }

    /// `g.live && g.external && g.scheduled && g.userBuffer && !g.nvdec` plus
    /// the negative/subcontext exclusions of phase 6.
    pub const fn video_openable(&self) -> bool {
        self.live
            && self.gr_scheduled
            && self.mode.external
            && self.user_buffer
            && !self.mode.negative
            && !self.mode.subcontext
            && !self.video.opened
    }

    /// The `nativeClientDispatch615` precondition (owner's own buffer client).
    pub const fn dispatchable(&self) -> bool {
        self.live && self.gr_scheduled && self.user_buffer && self.gr_fence != 0
    }
}

/// Result of claiming a free slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CreateGrant {
    /// `client615Slot_`.
    pub slot: usize,
    /// The slot carried a verified teardown record that was cleared.
    pub reset: bool,
    /// `operation == 3`: the caller-buffer variant.
    pub user_buffer: bool,
}

/// `nativeClient615` operation 4/5 pre-binding.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VideoBind {
    /// The first NVENC0 submit also opens the channel (0.180.207).
    pub bring_up: bool,
}

/// One connection's close transaction.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CloseOutcome {
    /// The owned client that close tried to tear down.
    pub teardown: Option<TeardownAttempt>,
    /// Teardown failed: the slot stays pinned and its buffers stay mapped.
    pub orphaned: bool,
    /// Bit `k` set: slot `k`'s caller buffer was released.
    pub released_buffers: u16,
}

impl CloseOutcome {
    const fn empty() -> CloseOutcome {
        CloseOutcome {
            teardown: None,
            orphaned: false,
            released_buffers: 0,
        }
    }
}

/// A teardown attempt made by `nativeClient615Close`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TeardownAttempt {
    pub slot: usize,
    pub ok: bool,
}

/// The sixteen slots.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SlotTable {
    slots: [ClientSlot; CLIENT_SLOTS],
}

impl Default for SlotTable {
    fn default() -> Self {
        Self::new()
    }
}

impl SlotTable {
    /// `selectClient615`: choose the slot a client path will work on.
    ///
    /// `busy` is `native615Busy_`; while it is set the active slot cannot
    /// change. Out-of-range slots and a slot change mid-operation are
    /// `kIOReturnBusy`.
    pub const fn select_client(slot: usize, busy: bool, current: usize) -> Result<usize, Return> {
        if slot >= CLIENT_SLOTS || (busy && slot != current) {
            Err(Return::Busy)
        } else {
            Ok(slot)
        }
    }

    /// All slots empty.
    pub const fn new() -> SlotTable {
        SlotTable {
            slots: [ClientSlot::empty(); CLIENT_SLOTS],
        }
    }

    /// Read-only view of every slot.
    pub const fn slots(&self) -> &[ClientSlot; CLIENT_SLOTS] {
        &self.slots
    }

    /// One slot, if the index is in range.
    pub fn slot(&self, index: usize) -> Option<&ClientSlot> {
        self.slots.get(index)
    }

    /// Mutable slot access for the shim that runs the transaction.
    pub fn slot_mut(&mut self, index: usize) -> Option<&mut ClientSlot> {
        self.slots.get_mut(index)
    }

    /// `ownedSlot615`: the first slot owned by this connection.
    pub fn owned_slot(&self, owner: ConnId) -> Option<usize> {
        self.slots.iter().position(|slot| slot.owner == Some(owner))
    }

    /// `anyOwned615`.
    pub fn any_owned(&self) -> bool {
        self.slots.iter().any(|slot| slot.owner.is_some())
    }

    /// `nativeClient615` operations 0/3: claim a slot for `owner`.
    ///
    /// `busy_slot` is `Some(client615Slot_)` while the runtime is busy; the
    /// slot currently being worked on may not be recycled under its own feet.
    pub fn create(
        &mut self,
        owner: ConnId,
        kind: ClientKind,
        busy_slot: Option<usize>,
    ) -> Result<CreateGrant, Return> {
        if self.owned_slot(owner).is_some() {
            return Err(Return::Busy);
        }
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if slot.owner.is_some() || slot.buffer_owner.is_some() {
                continue;
            }
            let mut reset = false;
            if slot.reusable(busy_slot, index) {
                slot.clear_gr();
                reset = true;
            }
            if !slot.available_for_new() {
                continue;
            }
            slot.owner = Some(owner);
            slot.user_buffer = matches!(kind, ClientKind::UserBuffer);
            if slot.user_buffer {
                slot.buffer_owner = Some(owner);
            }
            return Ok(CreateGrant {
                slot: index,
                reset,
                user_buffer: slot.user_buffer,
            });
        }
        Err(Return::Busy)
    }

    /// Record the mode flags `nativeIsolation615` stores before the setup.
    pub fn set_mode(&mut self, index: usize, mode: ClientMode) -> Result<(), Return> {
        let slot = self.slots.get_mut(index).ok_or(Return::BadArgument)?;
        slot.mode = mode;
        Ok(())
    }

    /// `mapUser()` succeeded: `nativeUserDatas_[slot]` now has pages.
    pub fn map_user_buffer(
        &mut self,
        index: usize,
        user_va: u64,
        user_next_va: u64,
    ) -> Result<(), Return> {
        let slot = self.slots.get_mut(index).ok_or(Return::BadArgument)?;
        if !slot.user_buffer || user_va == 0 || user_next_va < user_va {
            return Err(Return::BadArgument);
        }
        slot.buffer_live = true;
        slot.user_va = user_va;
        slot.user_next_va = user_next_va;
        Ok(())
    }

    /// `nativeClient615`'s rollback after a failed create.
    ///
    /// `reached_gpu` is `g.attempted`: the source drops the owner whenever the
    /// client is not live, but drops the buffer owner only when the attempt
    /// never reached the GPU (so a refused RM allocation keeps the caller's
    /// pages mapped until its connection closes).
    pub fn abort_create(&mut self, grant: CreateGrant, reached_gpu: bool) {
        if let Some(slot) = self.slots.get_mut(grant.slot) {
            slot.owner = None;
            if !reached_gpu {
                slot.buffer_owner = None;
                slot.user_buffer = false;
                slot.buffer_live = false;
            }
        }
    }

    /// Mark a client live after `runClientGr615(0)` returned success.
    pub fn mark_live(&mut self, index: usize, stage: Stage) -> Result<(), Return> {
        let slot = self.slots.get_mut(index).ok_or(Return::BadArgument)?;
        slot.attempted = true;
        slot.live = true;
        slot.gr_scheduled = true;
        slot.passed = true;
        slot.stage = stage;
        Ok(())
    }

    /// `runClientGr615(1)`'s first act: `g.tornDown=true; g.live=false`.
    pub fn begin_teardown(&mut self, index: usize) -> Result<(), Return> {
        let slot = self.slots.get_mut(index).ok_or(Return::BadArgument)?;
        slot.torn_down = true;
        slot.live = false;
        slot.gr_scheduled = false;
        Ok(())
    }

    /// Record the teardown result and apply the destroy rules.
    ///
    /// On success the owner is always released; the GR state is cleared only
    /// when the verified-teardown trio (stage 13, status 0) holds, which is the
    /// `bzero(&g)` condition in `nativeClient615`. On failure nothing is
    /// released: close must leave the slot orphaned.
    pub fn finish_teardown(&mut self, index: usize, code: Return) {
        let Some(slot) = self.slots.get_mut(index) else {
            return;
        };
        slot.status = code.raw();
        if !code.is_success() {
            return;
        }
        slot.owner = None;
        if slot.torn_down && matches!(slot.stage, Stage::TeardownComplete) {
            slot.clear_gr();
        }
    }

    /// `nativeClient615Close` first half: the slot that must be torn down.
    pub fn close_begin(&self, owner: ConnId) -> Option<usize> {
        self.owned_slot(owner)
    }

    /// `nativeClient615Close` second half.
    ///
    /// The caller passes the teardown result it got from running phase 1 (or
    /// `None` when the connection owned no client). Caller buffers are
    /// released only when the connection still owns its buffer slot and no
    /// longer owns a client there; a failed teardown leaves both pinned.
    pub fn close_finish(
        &mut self,
        owner: ConnId,
        teardown: Option<TeardownAttempt>,
    ) -> CloseOutcome {
        let mut outcome = CloseOutcome::empty();
        outcome.teardown = teardown;
        if let Some(attempt) = teardown {
            if !attempt.ok {
                outcome.orphaned = true;
            }
        }
        for (index, slot) in self.slots.iter_mut().enumerate() {
            let release = slot.buffer_owner == Some(owner) && slot.owner != Some(owner);
            if release {
                slot.buffer_owner = None;
                slot.buffer_live = false;
                slot.user_buffer = false;
                outcome.released_buffers |= 1 << index;
            }
        }
        if let Some(attempt) = teardown {
            if !attempt.ok && self.slots[attempt.slot].buffer_owner == Some(owner) {
                outcome.released_buffers &= !(1 << attempt.slot);
            }
        }
        outcome
    }

    /// Drop every owner and caller buffer (device stop/teardown path).
    pub fn release_all(&mut self) {
        for slot in &mut self.slots {
            slot.owner = None;
            slot.buffer_owner = None;
            slot.buffer_live = false;
            slot.live = false;
        }
    }

    /// `nativeClient615` operation 4/5 front half: bind the video engine and
    /// stage the pushbuffer descriptor.
    pub fn bind_video(
        &mut self,
        index: usize,
        engine: u32,
        pb_va: u64,
        pb_words: u64,
        submit: bool,
    ) -> Result<VideoBind, Return> {
        let slot = self.slots.get_mut(index).ok_or(Return::NotFound)?;
        if !slot.user_buffer {
            return Err(Return::NotFound);
        }
        if engine > 1 || (slot.video.opened && slot.video.engine != engine) {
            return Err(Return::BadArgument);
        }
        let bring_up = submit && engine == 1 && !slot.video.opened;
        if !slot.video.opened {
            slot.video.engine = engine;
        }
        if submit {
            slot.video.pb_va = pb_va;
            slot.video.pb_words = if pb_words > 0x1f_ffff {
                0
            } else {
                pb_words as u32
            };
        }
        Ok(VideoBind { bring_up })
    }

    /// Record the client's last observed HOST fence after setup work.
    pub fn set_gr_fence(&mut self, index: usize, fence: u32) -> Result<(), Return> {
        let slot = self.slots.get_mut(index).ok_or(Return::NotFound)?;
        slot.gr_fence = fence;
        Ok(())
    }

    /// `runClientGr615` phase 6 precondition.
    pub fn open_video_gate(&self, index: usize) -> Result<(), Return> {
        let slot = self.slots.get(index).ok_or(Return::NotFound)?;
        if slot.video_openable() {
            Ok(())
        } else {
            Err(Return::NotReady)
        }
    }

    /// Record a successful phase 6.
    pub fn opened_video(&mut self, index: usize, token: u32, promote: u32) -> Result<(), Return> {
        let slot = self.slots.get_mut(index).ok_or(Return::NotFound)?;
        if token == 0 || slot.video.opened {
            return Err(Return::BadArgument);
        }
        slot.video.opened = true;
        slot.video.scheduled = true;
        slot.video.token = token;
        slot.video.put = 0;
        slot.video.promote = promote;
        slot.video.status = 0;
        Ok(())
    }

    /// `runClientGr615` phase 7: one GPFIFO entry and a PUT bump.
    ///
    /// Returns the new PUT. The doorbell itself stays in the shim.
    pub fn submit_video(&mut self, index: usize) -> Result<u32, Return> {
        let slot = self.slots.get_mut(index).ok_or(Return::NotFound)?;
        if slot.video.faulted {
            return Err(Return::IoError);
        }
        let pb_va = slot.video.pb_va;
        let pb_words = slot.video.pb_words;
        let user_va = slot.user_va;
        let user_next_va = slot.user_next_va;
        if !slot.live
            || !slot.video.scheduled
            || slot.video.token == 0
            || pb_words == 0
            || pb_words > 0x1f_ffff
            || pb_va & 3 != 0
            || pb_va < user_va
            || pb_va >= user_next_va
            || u64::from(pb_words) * 4 > user_next_va - pb_va
        {
            return Err(Return::BadArgument);
        }
        let at = slot.video.put % 256;
        let next = (at + 1) % 256;
        slot.video.put = next;
        Ok(next)
    }

    /// `rcAtStage[step] = rcEvents_` bookkeeping for steps below 16.
    pub fn set_stage(&mut self, index: usize, stage: Stage) -> Result<(), Return> {
        let slot = self.slots.get_mut(index).ok_or(Return::BadArgument)?;
        slot.stage = stage;
        Ok(())
    }
}

/// One slot's pinned VRAM reservation across client re-creations.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Reservation {
    pub physical: u64,
    pub bytes: u64,
    pub generation: u32,
    pub free: bool,
}

/// `clientReserveFree/Physical/Bytes/Generation[slot]`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Reservations {
    slots: [Reservation; CLIENT_SLOTS],
    generation: u32,
    root_physical: u64,
}

impl Reservations {
    /// `generation` is the runtime epoch (`s->generation`); `root_physical` is
    /// the root GR reservation, which a client may never reuse.
    pub const fn new(generation: u32, root_physical: u64) -> Reservations {
        Reservations {
            slots: [Reservation {
                physical: 0,
                bytes: 0,
                generation: 0,
                free: false,
            }; CLIENT_SLOTS],
            generation,
            root_physical,
        }
    }

    /// `clientReserveFree[k] && bytes match && generation match`: take the
    /// pinned reservation without calling the allocator.
    pub fn reuse(&mut self, index: usize, bytes: u64) -> Option<u64> {
        let slot = self.slots.get_mut(index)?;
        if !slot.free || slot.bytes != bytes || slot.generation != self.generation {
            return None;
        }
        slot.free = false;
        Some(slot.physical)
    }

    /// Record a fresh `diagnosticVramReserve` result, enforcing the source's
    /// generation/size/collision checks.
    pub fn record(
        &mut self,
        index: usize,
        physical: u64,
        bytes: u64,
        generation: u32,
        expected_bytes: u64,
    ) -> Result<u64, Return> {
        if generation != self.generation
            || bytes != expected_bytes
            || physical == self.root_physical
        {
            return Err(Return::Offline);
        }
        let slot = self.slots.get_mut(index).ok_or(Return::BadArgument)?;
        *slot = Reservation {
            physical,
            bytes,
            generation,
            free: false,
        };
        Ok(physical)
    }

    /// Verified teardown returns the reservation to the free list.
    pub fn release(&mut self, index: usize, physical: u64) {
        if let Some(slot) = self.slots.get_mut(index) {
            if slot.physical == physical {
                slot.free = true;
            }
        }
    }

    /// One slot's record.
    pub fn slot(&self, index: usize) -> Option<&Reservation> {
        self.slots.get(index)
    }

    /// `resetGeneration()` moved: pinned reservations from the old epoch can
    /// no longer be reused.
    pub fn set_generation(&mut self, generation: u32) {
        self.generation = generation;
    }

    /// `layout.clientBytes + kClientTreeReserve615`.
    pub const fn reserve_bytes(client_bytes: u64) -> u64 {
        client_bytes + (72 << 20)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_engine_table() {
        assert_eq!(video_engine(0).unwrap().engine_type, 0x13);
        assert_eq!(video_engine(1).unwrap().engine_type, 0x1b);
        assert_eq!(video_engine(2).unwrap().chid, 7);
        assert!(video_engine(3).is_none());
    }

    #[test]
    fn empty_slots_are_not_reusable() {
        let slot = ClientSlot::empty();
        assert!(!slot.reusable(None, 0));
        assert!(slot.available_for_new());
    }
}
