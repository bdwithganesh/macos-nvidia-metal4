//! Fault records, shadow/replayable buffers, RC-vs-notice attribution and the
//! cancel/ack rules.
//!
//! Two buffers exist and they are not interchangeable:
//!
//! * the **non-replayable** shadow buffer (`clc369` `FAULT_BUFFER`, command
//!   `0x20800a9d`) sized by `nonReplayableFaultPlan615`;
//! * the **replayable** buffer (command `0x20800a9b`) sized by
//!   `replayableFaultPlan615`, used only by the fixed negative client and by
//!   the owned-fault cancel path.
//!
//! Every record is exactly 32 bytes. The decoder below reproduces the pinned
//! `clc369.h` bit layout; a 64-byte GMC notification is a different protocol
//! and is rejected, as the source does.
//!
//! Attribution follows `NVGspControl.cpp`:
//!
//! * an MMU-fault notice normally sets `gmcMmuFaultPending_` and increments
//!   `mmuNoticesUnpaired_`;
//! * an RC of type 31 on an owned client's video channel is attributed to that
//!   slot, and pairs with exactly one notice by count — either the notice
//!   clears the pending flag (it came first) or the RC leaves a single
//!   two-second absorb credit for the notice that follows;
//! * an RC that matches no owned channel is `otherMmuFault_`: it re-asserts
//!   pending, cancels any absorb credit and can never be cleared by an owned
//!   client's recovery.

use crate::stage::Stage;

/// `nvgsp::kFaultRecordBytes615`.
pub const FAULT_RECORD_BYTES: usize = 32;

/// `nvgsp::kShadowFaultMaxPages615`.
pub const SHADOW_FAULT_MAX_PAGES: u32 = 3000;

/// `nvgsp::kShadowFaultRegisterCommand615`.
pub const SHADOW_FAULT_REGISTER_COMMAND: u32 = 0x2080_0a9d;

/// `nvgsp::kReplayableFaultRegisterCommand615`.
pub const REPLAYABLE_FAULT_REGISTER_COMMAND: u32 = 0x2080_0a9b;

/// `nvgsp::kGmmuStaticInfoCommand615`.
pub const GMMU_STATIC_INFO_COMMAND: u32 = 0x2080_0a59;

/// MEM_OP TLB invalidate PDB_ALL (`mmuInvalidate(0x1)`).
pub const MEM_OP_PDB_ALL: u32 = 0x1;

/// MEM_OP TLB invalidate REPLAY_CANCEL_GLOBAL (`mmuInvalidate(0x11)`).
pub const MEM_OP_REPLAY_CANCEL_GLOBAL: u32 = 0x11;

/// `IOSleep(500)` after GET is advanced, before the cancel is trusted.
pub const CANCEL_SETTLE_NS: u64 = 500_000_000;

/// How long a single attributed NVDEC RC may absorb its notice.
pub const NVDEC_ABSORB_NS: u64 = 2_000_000_000;

/// The maximum number of pending records the external cancel accepts.
pub const MAX_EXTERNAL_CANCEL_PENDING: u32 = 8;

/// `NV2080_CTRL_CMD_CLK_PMUMON_CLK_DOMAINS_GET_SAMPLES` (`0x20801037`).
pub const CLK_SAMPLES_COMMAND: u32 = 0x2080_1037;

/// Fault types from the pinned `clc369.h` enums used on Ada.
pub mod fault_type {
    /// `NV_FAULT_TYPE_PDE` (cross-VAS probe).
    pub const PDE: u32 = 0;
    /// `NV_FAULT_TYPE_VIRTUAL_WRITE`.
    pub const VIRTUAL_WRITE: u32 = 1;
    /// `NV_FAULT_TYPE_READ_ONLY_VIOLATION`.
    pub const READ_ONLY_VIOLATION: u32 = 6;
}

/// A malformed fault record, buffer plan or cancel observation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FaultError {
    /// The 32-byte packet's valid bit (bit 31 of word 7) is clear.
    InvalidRecord,
    /// `bytes != 32`.
    WrongRecordSize,
    /// The static info carries metadata this path does not own.
    MetadataPresent,
    /// The buffer is smaller than one record or not a record multiple.
    BadBufferSize,
    /// The buffer exceeds the 3000-page (or 256-page) ABI bound.
    BufferTooLarge,
    /// Queue capacity does not equal `nonReplayableBytes / 32`.
    WrongCapacity,
    /// `msgSize != 32`.
    WrongMessageSize,
    /// The queue names an allocator/data pointer; this path owns neither.
    ManagedQueue,
    /// `get`/`put` outside the ring, or a ring that cannot hold one record.
    BadIndex,
    /// Nothing pending (the work is a hang, not a fault).
    NoPending,
    /// More pending records than the external cancel may consume.
    TooManyPending,
    /// `entries * 32` does not fit the registered replay buffer.
    BufferMismatch,
    /// A record is not this client's own fault.
    NotOurs,
    /// The GET advance named an out-of-range or non-monotonic index.
    BadAdvance,
}

/// One `clc369` fault record.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct FaultRecord {
    pub instance_page_address: u64,
    pub fault_page_address: u64,
    pub timestamp: u64,
    pub instance_aperture: u32,
    pub address_physical_aperture: u32,
    pub engine_id: u32,
    pub fault_type: u32,
    pub client_id: u32,
    pub access_type: u32,
    pub mmu_client_type: u32,
    pub gpc_id: u32,
    pub replayable: bool,
    pub protected_mode: bool,
    pub replayable_enabled: bool,
}

#[inline]
fn word(raw: &[u8], at: usize) -> u32 {
    u32::from(raw[at])
        | u32::from(raw[at + 1]) << 8
        | u32::from(raw[at + 2]) << 16
        | u32::from(raw[at + 3]) << 24
}

/// Decode exactly one 32-byte `clc369` packet.
///
/// Field extraction matches `nvgsp::decodeFaultRecord615`: the instance and
/// fault addresses keep only bits 39:12 of the two words, the low two bits of
/// the address word are the physical aperture, and the flags word carries the
/// valid bit, type, client and access fields.
pub fn decode_record(raw: &[u8]) -> Option<FaultRecord> {
    if raw.len() != FAULT_RECORD_BYTES {
        return None;
    }
    let flags = word(raw, 28);
    if flags & 0x8000_0000 == 0 {
        return None;
    }
    let inst = word(raw, 0);
    let addr = word(raw, 8);
    Some(FaultRecord {
        instance_page_address: u64::from(word(raw, 4)) << 32 | u64::from(inst & 0xffff_f000),
        fault_page_address: u64::from(word(raw, 12)) << 32 | u64::from(addr & 0xffff_f000),
        timestamp: u64::from(word(raw, 20)) << 32 | u64::from(word(raw, 16)),
        instance_aperture: (inst >> 8) & 3,
        address_physical_aperture: addr & 3,
        engine_id: word(raw, 24) & 0x1ff,
        fault_type: flags & 31,
        replayable: (flags >> 7) & 1 != 0,
        client_id: (flags >> 8) & 0x7f,
        access_type: (flags >> 16) & 15,
        mmu_client_type: (flags >> 20) & 1,
        gpc_id: (flags >> 24) & 31,
        protected_mode: (flags >> 29) & 1 != 0,
        replayable_enabled: (flags >> 30) & 1 != 0,
    })
}

/// `nvgsp::GmmuStaticInfo615`: the four sizes the subdevice reports.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct GmmuStaticInfo {
    pub replayable_bytes: u32,
    pub replayable_metadata_bytes: u32,
    pub non_replayable_bytes: u32,
    pub non_replayable_metadata_bytes: u32,
}

/// Non-replayable buffer sizing: pages to register, usable queue entries.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ShadowFaultPlan {
    pub pages: u32,
    /// `bytes / 32 - 1`: the non-managed circular queue wastes one slot.
    pub usable_entries: u32,
}

/// `nvgsp::nonReplayableFaultPlan615`.
pub fn non_replayable_plan(info: &GmmuStaticInfo) -> Result<ShadowFaultPlan, FaultError> {
    if info.non_replayable_metadata_bytes != 0 {
        return Err(FaultError::MetadataPresent);
    }
    let bytes = info.non_replayable_bytes;
    if bytes < 64 || bytes % FAULT_RECORD_BYTES as u32 != 0 {
        return Err(FaultError::BadBufferSize);
    }
    if bytes > SHADOW_FAULT_MAX_PAGES * 4096 {
        return Err(FaultError::BufferTooLarge);
    }
    Ok(ShadowFaultPlan {
        pages: bytes.div_ceil(4096),
        usable_entries: bytes / FAULT_RECORD_BYTES as u32 - 1,
    })
}

/// `nvgsp::replayableFaultPlan615`: pages for the 256-entry ABI.
pub fn replayable_plan(info: &GmmuStaticInfo) -> Result<u32, FaultError> {
    if info.replayable_metadata_bytes != 0 {
        return Err(FaultError::MetadataPresent);
    }
    let bytes = info.replayable_bytes;
    if bytes < 64 || bytes % FAULT_RECORD_BYTES as u32 != 0 {
        return Err(FaultError::BadBufferSize);
    }
    if bytes > 256 * 4096 {
        return Err(FaultError::BufferTooLarge);
    }
    Ok(bytes.div_ceil(4096))
}

/// The 192-byte `nvgsp::ShadowFaultQueue615` header as read from the queue page.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FaultQueueHeader {
    pub capacity: u64,
    pub allocator: u64,
    pub data: u64,
    pub msg_size: u64,
    pub get: u64,
    pub put: u64,
}

impl FaultQueueHeader {
    /// The unmanaged queue the source initialises: `capacity = usable + 1`,
    /// `msgSize = 32`, both pointers NULL.
    pub const fn new(usable_entries: u32) -> FaultQueueHeader {
        FaultQueueHeader {
            capacity: usable_entries as u64 + 1,
            allocator: 0,
            data: 0,
            msg_size: FAULT_RECORD_BYTES as u64,
            get: 0,
            put: 0,
        }
    }

    /// `nvgsp::snapshotNativeFault615`'s validity predicate for one epoch.
    pub fn validate(&self, info: &GmmuStaticInfo) -> Result<(), FaultError> {
        non_replayable_plan(info)?;
        if self.capacity != u64::from(info.non_replayable_bytes / FAULT_RECORD_BYTES as u32) {
            return Err(FaultError::WrongCapacity);
        }
        if self.msg_size != FAULT_RECORD_BYTES as u64 {
            return Err(FaultError::WrongMessageSize);
        }
        if self.allocator != 0 || self.data != 0 {
            return Err(FaultError::ManagedQueue);
        }
        if self.capacity <= 1 || self.get >= self.capacity || self.put >= self.capacity {
            return Err(FaultError::BadIndex);
        }
        Ok(())
    }

    /// `(put + capacity - get) % capacity`.
    pub fn pending(&self, info: &GmmuStaticInfo) -> Result<u64, FaultError> {
        self.validate(info)?;
        Ok((self.put + self.capacity - self.get) % self.capacity)
    }
}

/// A pending MMU notice either paired with an owned NVDEC RC or queued.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoticeOutcome {
    /// It belonged to an RC already attributed to an owned video channel; the
    /// pending flag is untouched and the event counter still increments.
    AbsorbedNvdec,
    /// It is unpaired: `gmcMmuFaultPending_` is set and it cannot be cleared
    /// by anything but a matching attributed RC.
    Queued,
}

/// One `RC_TRIGGERED` (0x1004) payload.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct RcEvent {
    /// `rc[0]`, the `NV2080_ENGINE_TYPE_*` that faulted (0x13 NVDEC0, 0x1b NVENC0).
    pub engine: u32,
    /// `rc[1]`, the channel id.
    pub chid: u32,
    /// `rc[4]`, the exception type (31 = MMU fault).
    pub except_type: u32,
    /// `(rc[8] << 32) | rc[7]`.
    pub fault_va: u64,
}

/// What the attribution scan needs from each client slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct VideoChannelView {
    pub live: bool,
    pub video_scheduled: bool,
    /// `NV2080_ENGINE_TYPE_*` of `nvdecVideo`.
    pub video_engine: u32,
    /// `nvdecToken`, whose low 16 bits are the channel id.
    pub video_token: u32,
    /// Output: set when an RC is attributed to this slot (`nvdecFaulted`).
    pub faulted: bool,
}

/// Result of one `RC_TRIGGERED` delivery.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RcOutcome {
    /// Not an MMU fault; only counted/logged.
    OtherException,
    /// Attributed to this owned client's video channel; `faulted` was set.
    Attributed { slot: usize },
    /// No owned channel matched: pending was re-asserted and the epoch is
    /// permanently `otherMmuFault_` for attribution purposes.
    Unattributed,
}

/// The pairing/attribution state of `NVGspControl`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FaultTracker {
    /// `gmcMmuFaultPending_`.
    pub pending: bool,
    /// `mmuNoticesUnpaired_`.
    pub notices_unpaired: u32,
    /// `nvdecRcUnpaired_` (at most one credit).
    pub nvdec_rc_unpaired: u32,
    /// `otherMmuFault_`.
    pub other_mmu_fault: bool,
    /// `nvdecAbsorbUntil_` in nanoseconds.
    pub absorb_until: u64,
    /// `mmuFaultEvents_`.
    pub mmu_fault_events: u64,
    /// `rcEvents_`.
    pub rc_events: u64,
    /// `rcChidLog_[8]`, indexed by `rcEvents_ % 8`.
    pub rc_chid_log: [u32; 8],
    /// The last RC delivered, for the strict `attributed_cancel` check.
    pub last_rc: Option<RcEvent>,
}

impl Default for FaultTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl FaultTracker {
    /// No fault seen in this epoch.
    pub const fn new() -> FaultTracker {
        FaultTracker {
            pending: false,
            notices_unpaired: 0,
            nvdec_rc_unpaired: 0,
            other_mmu_fault: false,
            absorb_until: 0,
            mmu_fault_events: 0,
            rc_events: 0,
            rc_chid_log: [0; 8],
            last_rc: None,
        }
    }

    /// A new signed-firmware init / reset: drop pairing and pending, keep the
    /// counters (they are pinged separately in `NVGspControl.cpp:1341`).
    pub fn clear_epoch(&mut self) {
        self.pending = false;
        self.notices_unpaired = 0;
        self.nvdec_rc_unpaired = 0;
        self.other_mmu_fault = false;
        self.absorb_until = 0;
    }

    /// A full reset: pairing and both event counters restart.
    pub fn reset(&mut self) {
        self.clear_epoch();
        self.mmu_fault_events = 0;
        self.rc_events = 0;
        self.rc_chid_log = [0; 8];
        self.last_rc = None;
    }

    /// `rpc.function == kMmuFaultQueued` (`0x1005`): counted only.
    pub fn queued_event(&mut self) {
        self.mmu_fault_events = self.mmu_fault_events.saturating_add(1);
    }

    /// One GMC MMU-fault notice.
    pub fn on_notice(&mut self, now: u64) -> NoticeOutcome {
        if self.nvdec_rc_unpaired > 0 && !self.other_mmu_fault && now <= self.absorb_until {
            self.nvdec_rc_unpaired -= 1;
            self.mmu_fault_events = self.mmu_fault_events.saturating_add(1);
            NoticeOutcome::AbsorbedNvdec
        } else {
            // A stale credit never absorbs a later notice.
            self.nvdec_rc_unpaired = 0;
            self.notices_unpaired = self.notices_unpaired.saturating_add(1);
            self.pending = true;
            self.mmu_fault_events = self.mmu_fault_events.saturating_add(1);
            NoticeOutcome::Queued
        }
    }

    /// One `RC_TRIGGERED`.
    pub fn on_rc(&mut self, rc: RcEvent, slots: &mut [VideoChannelView], now: u64) -> RcOutcome {
        self.rc_chid_log[(self.rc_events % 8) as usize] = rc.chid;
        self.rc_events = self.rc_events.saturating_add(1);
        self.last_rc = Some(rc);
        if rc.except_type != 31 {
            return RcOutcome::OtherException;
        }
        let mut owner = None;
        for (index, slot) in slots.iter().enumerate() {
            if slot.live
                && slot.video_scheduled
                && rc.engine == slot.video_engine
                && (slot.video_token & 0xffff) == rc.chid
            {
                owner = Some(index);
                break;
            }
        }
        let Some(index) = owner else {
            // Fail closed: any other fault in the epoch re-asserts pending
            // (even after an absorb) and cancels an outstanding credit.
            self.other_mmu_fault = true;
            self.nvdec_rc_unpaired = 0;
            if self.notices_unpaired > 0 {
                self.notices_unpaired -= 1;
            }
            self.pending = true;
            return RcOutcome::Unattributed;
        };
        slots[index].faulted = true;
        if self.notices_unpaired > 0 {
            // Its notice came first: consume one and clear pending when this
            // was the last unpaired notice and nothing else faulted.
            self.notices_unpaired -= 1;
            if self.notices_unpaired == 0 && !self.other_mmu_fault && self.pending {
                self.pending = false;
            }
        } else if self.nvdec_rc_unpaired == 0 && !self.other_mmu_fault {
            // One credit, never extended.
            self.nvdec_rc_unpaired = 1;
            self.absorb_until = now.saturating_add(NVDEC_ABSORB_NS);
        }
        RcOutcome::Attributed { slot: index }
    }

    /// The strict single-RC attribution of `nativeIsolation615` operation 15.
    ///
    /// `chid` is `g.token & 0xffff`, `target` is
    /// `(g.va + g.bytes - 0x10000) & !0xfff`. Exactly one RC must have been
    /// seen since boot, it must be engine 1 / type 31 on this client's channel
    /// at the target page, and the client must be the external negative one.
    pub fn attributed_cancel(
        &self,
        chid: u32,
        target: u64,
        negative: bool,
        external: bool,
    ) -> bool {
        let Some(rc) = self.last_rc else {
            return false;
        };
        self.rc_events == 1
            && rc.chid == chid
            && rc.engine == 1
            && rc.except_type == 31
            && (rc.fault_va & !0xfff) == target
            && negative
            && external
    }

    /// The burst-tolerant attribution of `recoverOwnedFault615` (0.180.183).
    ///
    /// One fault can raise a burst on the same channel (seen: type 109 CTXSW
    /// timeout, then type 31 MMU fault). Accept 1..=8 RCs when every one since
    /// the submission was on this channel and the last is the MMU fault.
    pub fn attributed_burst(&self, rc_before: u64, chid: u32, engine: u32) -> bool {
        let new = self.rc_events.saturating_sub(rc_before);
        if !(1..=8).contains(&new) || !self.pending {
            return false;
        }
        for i in 0..new {
            if self.rc_chid_log[((rc_before + i) % 8) as usize] != chid {
                return false;
            }
        }
        matches!(
            self.last_rc,
            Some(rc) if rc.chid == chid && rc.engine == engine && rc.except_type == 31
        )
    }

    /// `true` when nothing makes the epoch un-attributable.
    pub const fn clean(&self) -> bool {
        !self.pending && !self.other_mmu_fault && self.notices_unpaired == 0
    }
}

/// The BAR0 replay ring registers (`0x100e40..0x100e4c`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct CancelRegs {
    /// Bit 31 is "published"; bits 19:0 are the entry count.
    pub size: u32,
    /// Bits 19:0 are the GET index.
    pub get: u32,
    /// Bits 19:0 are the PUT index.
    pub put: u32,
}

impl CancelRegs {
    /// `size & 0xfffff`.
    pub const fn entries(&self) -> u32 {
        self.size & 0x000f_ffff
    }

    /// `(put + entries - get) % entries`, 0 when the ring is not published.
    /// The index fields carry flag bits on real hardware, so only bits 19:0
    /// are used (`getPtr = get & 0xfffff`).
    pub const fn pending(&self) -> u32 {
        let entries = self.entries();
        if entries == 0 {
            0
        } else {
            let get = self.get & 0x000f_ffff;
            let put = self.put & 0x000f_ffff;
            (put + entries - get) % entries
        }
    }
}

/// A validated cancel: which entries will be consumed and GET's new value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CancelPlan {
    pub entries: u32,
    pub get: u32,
    pub put: u32,
    pub pending: u32,
}

/// The GET advance after the cancel fence, including late arrivals.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CancelAdvance {
    pub final_put: u32,
    /// Records that arrived while the cancel ran.
    pub late: u32,
    /// `pending + late`: every record the cancel consumed.
    pub total: u32,
}

fn owned_record(raw: &[u8; FAULT_RECORD_BYTES], instance: u64) -> bool {
    let inst = (u64::from(word(raw, 4)) << 32) | u64::from(word(raw, 0) & 0xffff_f000);
    inst == instance && (word(raw, 28) & 0x8000_0000) != 0
}

/// Validate the external cancel (phase 2): 1..=8 pending records, all of them
/// this client's own.
pub fn plan_external_cancel(
    regs: CancelRegs,
    replay_bytes: usize,
    instance: u64,
    records: &[[u8; FAULT_RECORD_BYTES]],
) -> Result<CancelPlan, FaultError> {
    plan_cancel(regs, replay_bytes, instance, records, true)
}

/// Validate the owned-client cancel (phase 4): any non-zero pending count; a
/// stall with none is a hang, reported as [`FaultError::NoPending`].
pub fn plan_owned_cancel(
    regs: CancelRegs,
    replay_bytes: usize,
    instance: u64,
    records: &[[u8; FAULT_RECORD_BYTES]],
) -> Result<CancelPlan, FaultError> {
    plan_cancel(regs, replay_bytes, instance, records, false)
}

fn plan_cancel(
    regs: CancelRegs,
    replay_bytes: usize,
    instance: u64,
    records: &[[u8; FAULT_RECORD_BYTES]],
    external: bool,
) -> Result<CancelPlan, FaultError> {
    if regs.size >> 31 == 0 {
        return Err(FaultError::BadIndex);
    }
    let entries = regs.entries();
    if entries == 0 {
        return Err(FaultError::BadIndex);
    }
    if u64::from(entries) * FAULT_RECORD_BYTES as u64 > replay_bytes as u64 {
        return Err(FaultError::BufferMismatch);
    }
    if records.len() < entries as usize {
        return Err(FaultError::BufferMismatch);
    }
    let get = regs.get & 0x000f_ffff;
    let put = regs.put & 0x000f_ffff;
    if get >= entries || put >= entries {
        return Err(FaultError::BadIndex);
    }
    let pending = regs.pending();
    if pending == 0 {
        return Err(FaultError::NoPending);
    }
    if external && pending > MAX_EXTERNAL_CANCEL_PENDING {
        return Err(FaultError::TooManyPending);
    }
    for i in 0..pending {
        let raw = &records[((get + i) % entries) as usize];
        if !owned_record(raw, instance) {
            return Err(FaultError::NotOurs);
        }
    }
    Ok(CancelPlan {
        entries,
        get,
        put,
        pending,
    })
}

/// Apply the post-fence GET advance of the owned cancel (phase 4).
///
/// The PUT may have advanced while the invalidate ran; every late record must
/// still be ours and the advance must stay inside the ring.
pub fn advance_cancel_get(
    plan: CancelPlan,
    final_put: u32,
    instance: u64,
    records: &[[u8; FAULT_RECORD_BYTES]],
) -> Result<CancelAdvance, FaultError> {
    let final_put = final_put & 0x000f_ffff;
    if final_put >= plan.entries {
        return Err(FaultError::BadAdvance);
    }
    let late = (final_put + plan.entries - plan.put) % plan.entries;
    if late >= plan.entries - plan.pending {
        return Err(FaultError::BadAdvance);
    }
    for i in 0..late {
        let raw = &records[((plan.put + i) % plan.entries) as usize];
        if !owned_record(raw, instance) {
            return Err(FaultError::NotOurs);
        }
    }
    Ok(CancelAdvance {
        final_put,
        late,
        total: plan.pending + late,
    })
}

/// `nvgsp::ownedWriteFault615`.
pub fn owned_write_fault(record: &FaultRecord, instance: u64, page: u64, fault_type: u32) -> bool {
    instance != 0
        && page != 0
        && (instance | page) & 4095 == 0
        && record.instance_page_address == instance
        && record.fault_page_address == page
        && record.fault_type == fault_type
        && record.access_type == fault_type::VIRTUAL_WRITE
        && !record.replayable
}

/// Mode 2: the client's store hit a page root maps read-only.
pub fn owned_read_only_denial(record: &FaultRecord, instance: u64, page: u64) -> bool {
    owned_write_fault(record, instance, page, fault_type::READ_ONLY_VIOLATION)
}

/// Mode 5: A's write to B's VA finds no PDE in A's private tree.
pub fn owned_cross_vas_denial(record: &FaultRecord, instance: u64, page: u64) -> bool {
    owned_write_fault(record, instance, page, fault_type::PDE)
}

/// `false` when the fault record cannot be part of the owned probe; also
/// encodes the stage-3 observation rule of `snapshotNativeFault615`.
pub fn probe_record_matches(
    record: &FaultRecord,
    mode: u8,
    instances: [u64; 2],
    pages: [u64; 2],
) -> bool {
    match mode {
        2 => owned_read_only_denial(record, instances[0], pages[0]),
        5 => owned_cross_vas_denial(record, instances[0], pages[1]),
        _ => false,
    }
}

/// The client's `stage` after a fault: a record seen before the NAK submission
/// still leaves the machine at [`Stage::SetupHostFence`] (step 8 not reached),
/// which is exactly what operation 14 requires.
pub const fn cancelable_stage(stage: Stage) -> bool {
    matches!(stage, Stage::SetupHostFence)
}

/// The number of non-replayable records a valid snapshot may hold.
pub fn fault_pending_count(header: &FaultQueueHeader, info: &GmmuStaticInfo) -> Option<u64> {
    header.pending(info).ok()
}
