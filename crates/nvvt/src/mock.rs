//! Test doubles for every boundary trait.
//!
//! These are compiled into the library (not behind `#[cfg(test)]`) so the
//! integration tests under `tests/` and any host-side harness can drive a
//! session without IOKit, CoreMedia or CoreVideo. A mock is moved into the
//! session; what a test needs to inspect afterwards lives in a shared log
//! (`Rc<RefCell<…>>`) so no `unsafe` and no borrowed buffer is needed:
//!
//! ```no_run
//! use std::rc::Rc;
//! use nvvt::mock::{EngineLog, MockEngine};
//! let log = Rc::new(std::cell::RefCell::new(EngineLog::default()));
//! let engine = MockEngine::with_log(log.clone());
//! // … session …
//! assert_eq!(log.borrow().submits.len(), 24);
//! ```
//!
//! Nothing here is a decoder: [`MockEngine`] accepts every submit and returns
//! the fence value the test chose, so the surfaces stay zeroed. A test that
//! needs real pixels writes them into a surface before decoding, or calls
//! [`crate::session::detile_plane`] directly.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use nvgsp_video::h264::Addrs;
use nvgsp_video::hevc;

use crate::flags::InfoFlags;
use crate::format::PixelBufferAttributes;
use crate::handoff::{
    CeDetileRequest, Engine, HevcSurfacePlan, INPUT_BYTES, PUSH_BYTES, SurfacePlan, h264_addrs,
};
use crate::osstatus::{NO_ERR, Status};
use crate::traits::{
    BlockBuffer, Clock, FrameToken, PixelBuffer, PlaneMut, SampleBuffer, VtSession,
};

// --- clock ------------------------------------------------------------------

/// A clock that only moves when [`MockClock::advance_ns`] or a `sleep` says so.
#[derive(Debug, Default)]
pub struct MockClock {
    now_ns: Cell64,
}

/// `Cell<u64>` with a name that keeps the struct literal short.
type Cell64 = Cell<u64>;

impl MockClock {
    /// A clock at zero.
    pub fn new() -> Self {
        Self::default()
    }

    /// Move time forward.
    pub fn advance_ns(&self, ns: u64) {
        self.now_ns.set(self.now_ns.get() + ns);
    }

    /// Current time.
    pub fn now(&self) -> u64 {
        self.now_ns.get()
    }
}

impl Clock for MockClock {
    fn now_ns(&self) -> u64 {
        self.now_ns.get()
    }

    fn sleep_us(&self, us: u32) {
        self.advance_ns(us as u64 * 1_000);
    }
}

// --- sample -----------------------------------------------------------------

/// `CMBlockBuffer` over an owned byte vector.
#[derive(Clone, Debug, Default)]
pub struct MockBlockBuffer {
    pub data: Vec<u8>,
    /// Make `copy_data` fail (`CMBlockBufferCopyDataBytes` non-zero).
    pub fail_copy: bool,
}

impl BlockBuffer for MockBlockBuffer {
    fn data_length(&self) -> usize {
        self.data.len()
    }

    fn copy_data(&self, dst: &mut [u8]) -> bool {
        if self.fail_copy || dst.len() != self.data.len() {
            return false;
        }
        dst.copy_from_slice(&self.data);
        true
    }
}

/// `CMSampleBuffer` with at most one data buffer.
#[derive(Clone, Debug)]
pub struct MockSampleBuffer {
    pub block: Option<MockBlockBuffer>,
    /// `CMSampleBufferGetNumSamples` — 1 for a normal sample.
    pub num_samples: usize,
}

impl MockSampleBuffer {
    /// A sample carrying `data` with one sample in it.
    pub fn new(data: Vec<u8>) -> Self {
        Self {
            block: Some(MockBlockBuffer {
                data,
                fail_copy: false,
            }),
            num_samples: 1,
        }
    }

    /// A sample whose data buffer is missing.
    pub fn without_data() -> Self {
        Self {
            block: None,
            num_samples: 1,
        }
    }
}

impl SampleBuffer for MockSampleBuffer {
    fn num_samples(&self) -> usize {
        self.num_samples
    }

    fn data_buffer(&self) -> Option<&dyn BlockBuffer> {
        self.block.as_ref().map(|b| b as &dyn BlockBuffer)
    }
}

// --- pixel buffer -----------------------------------------------------------

/// A lockable `CVPixelBuffer` made of `Vec<u8>` planes.
#[derive(Clone, Debug)]
pub struct MockPixelBuffer {
    pub format: u32,
    pub width: usize,
    pub height: usize,
    /// One buffer per plane, `pitch * rows` long.
    pub planes: Vec<Vec<u8>>,
    pub pitches: Vec<usize>,
    pub locked: bool,
    pub lock_fails: bool,
    pub iosurface: Option<u32>,
    pub addresses: [u64; 2],
    /// Mirrors `locked` into the session so `emit` can report it.
    pub lock_cell: Rc<Cell<bool>>,
}

impl MockPixelBuffer {
    /// A two-plane NV12/P010 buffer with 64-byte-aligned pitches.
    pub fn nv12(format: u32, width: usize, height: usize, bytes_per_sample: usize) -> Self {
        let pitch0 = (width * bytes_per_sample + 63) & !63;
        let pitch1 = pitch0;
        Self {
            format,
            width,
            height,
            planes: vec![vec![0u8; pitch0 * height], vec![0u8; pitch1 * (height / 2)]],
            pitches: vec![pitch0, pitch1],
            locked: false,
            lock_fails: false,
            iosurface: Some(7),
            addresses: [0x7f00_0000, 0x7f01_0000],
            lock_cell: Rc::new(Cell::new(false)),
        }
    }

    /// The `(format, width, height)` tuple a test checks against.
    pub fn shape(&self) -> (u32, usize, usize) {
        (self.format, self.width, self.height)
    }
}

impl PixelBuffer for MockPixelBuffer {
    fn pixel_format(&self) -> u32 {
        self.format
    }

    fn width(&self) -> usize {
        self.width
    }

    fn height(&self) -> usize {
        self.height
    }

    fn plane_count(&self) -> usize {
        self.planes.len()
    }

    fn lock(&mut self) -> bool {
        if self.lock_fails {
            return false;
        }
        self.locked = true;
        self.lock_cell.set(true);
        true
    }

    fn unlock(&mut self) {
        self.locked = false;
        self.lock_cell.set(false);
    }

    fn plane(&mut self, index: usize) -> Option<PlaneMut<'_>> {
        let pitch = *self.pitches.get(index)?;
        let data = self.planes.get_mut(index)?;
        Some(PlaneMut { data, pitch })
    }

    fn plane_pitch(&self, index: usize) -> usize {
        self.pitches.get(index).copied().unwrap_or(0)
    }

    fn plane_address(&self, index: usize) -> u64 {
        self.addresses.get(index).copied().unwrap_or(0)
    }

    fn iosurface_id(&self) -> Option<u32> {
        self.iosurface
    }
}

// --- VideoToolbox session ---------------------------------------------------

/// Shape overrides for the buffers [`MockVtSession`] hands out.
#[derive(Clone, Copy, Debug)]
pub struct PixelTemplate {
    pub format: u32,
    pub width: usize,
    pub height: usize,
    /// Number of planes; 2 is the only value `emitSurface` accepts.
    pub plane_count: usize,
    pub iosurface: Option<u32>,
    pub lock_fails: bool,
}

/// One `VTDecoderSessionEmitDecodedFrame` call.
#[derive(Clone, Debug)]
pub struct EmitRecord {
    pub frame: FrameToken,
    pub status: Status,
    pub info: InfoFlags,
    /// `(format, width, height)` of the image, `None` when NULL was passed.
    pub image: Option<(u32, usize, usize)>,
    /// `CVPixelBufferLockBaseAddress` state at the emit call — the C unlocks
    /// first (`NVVTDecoder.cpp:299`).
    pub locked: bool,
    /// Plane 0 bytes as they were at the emit call.
    pub plane0: Vec<u8>,
    /// Plane 1 bytes as they were at the emit call.
    pub plane1: Vec<u8>,
}

/// Everything a test wants to see from the `VTDecoderSession` side.
#[derive(Clone, Debug, Default)]
pub struct VtLog {
    pub attributes: Vec<PixelBufferAttributes>,
    pub emits: Vec<EmitRecord>,
    /// Buffers created by `create_pixel_buffer`.
    pub created: usize,
}

impl VtLog {
    /// The frames emitted with `kVTDecodeInfo_FrameDropped`.
    pub fn dropped(&self) -> impl Iterator<Item = &EmitRecord> {
        self.emits
            .iter()
            .filter(|e| e.info.contains(InfoFlags::FRAME_DROPPED))
    }

    /// Frames emitted with an image.
    pub fn shown(&self) -> impl Iterator<Item = &EmitRecord> {
        self.emits.iter().filter(|e| e.image.is_some())
    }
}

/// The `VTDecoderSession` half of a session.
pub struct MockVtSession {
    /// Observations, shared with the test.
    pub log: Rc<RefCell<VtLog>>,
    /// Answer of `set_pixel_buffer_attributes`.
    pub attribute_status: Status,
    /// Answer of `emit`.
    pub emit_status: Status,
    /// Force `create_pixel_buffer` to return `None`.
    pub fail_pool: bool,
    /// Override the pool's buffers.
    pub template: Option<PixelTemplate>,
    /// Lock state of the buffer handed to the last `create_pixel_buffer`.
    lock_cell: Rc<Cell<bool>>,
}

impl Default for MockVtSession {
    fn default() -> Self {
        Self {
            log: Rc::new(RefCell::new(VtLog::default())),
            attribute_status: NO_ERR,
            emit_status: NO_ERR,
            fail_pool: false,
            template: None,
            lock_cell: Rc::new(Cell::new(false)),
        }
    }
}

impl MockVtSession {
    /// A session that accepts attributes and emits successfully.
    pub fn new() -> Self {
        Self::default()
    }

    /// A session that records into `log`.
    pub fn with_log(log: Rc<RefCell<VtLog>>) -> Self {
        Self {
            log,
            ..Self::default()
        }
    }
}

impl VtSession for MockVtSession {
    fn set_pixel_buffer_attributes(&mut self, attributes: &PixelBufferAttributes) -> Status {
        self.log.borrow_mut().attributes.push(*attributes);
        self.attribute_status
    }

    fn create_pixel_buffer(&mut self) -> Option<Box<dyn PixelBuffer>> {
        if self.fail_pool {
            return None;
        }
        let attributes =
            self.log
                .borrow()
                .attributes
                .last()
                .copied()
                .unwrap_or(PixelBufferAttributes {
                    width: 0,
                    height: 0,
                    pixel_format: 0,
                    iosurface_properties: false,
                });
        let t = self.template.unwrap_or(PixelTemplate {
            format: attributes.pixel_format,
            width: attributes.width.max(0) as usize,
            height: attributes.height.max(0) as usize,
            plane_count: 2,
            iosurface: Some(7),
            lock_fails: false,
        });
        let bytes_per_sample = if t.format == crate::format::PIXEL_FORMAT_X420 {
            2
        } else {
            1
        };
        let mut pixel = MockPixelBuffer::nv12(t.format, t.width, t.height, bytes_per_sample);
        pixel.planes.truncate(t.plane_count);
        pixel.pitches.truncate(t.plane_count);
        pixel.iosurface = t.iosurface;
        pixel.lock_fails = t.lock_fails;
        pixel.lock_cell = self.lock_cell.clone();
        self.log.borrow_mut().created += 1;
        Some(Box::new(pixel))
    }

    fn emit(
        &mut self,
        frame: FrameToken,
        status: Status,
        info: InfoFlags,
        image: Option<&mut dyn PixelBuffer>,
    ) -> Status {
        let (shape, locked, plane0, plane1) = match image {
            Some(p) => {
                let shape = (p.pixel_format(), p.width(), p.height());
                let locked = self.lock_cell.get();
                let p0 = p
                    .plane(0)
                    .map(|plane| plane.data.to_vec())
                    .unwrap_or_default();
                let p1 = p
                    .plane(1)
                    .map(|plane| plane.data.to_vec())
                    .unwrap_or_default();
                (Some(shape), locked, p0, p1)
            }
            None => (None, false, Vec::new(), Vec::new()),
        };
        self.log.borrow_mut().emits.push(EmitRecord {
            frame,
            status,
            info,
            image: shape,
            locked,
            plane0,
            plane1,
        });
        self.emit_status
    }
}

// --- NVDEC engine -----------------------------------------------------------

/// Everything a test wants to see from the NVDEC side.
#[derive(Clone, Debug, Default)]
pub struct EngineLog {
    pub opens: usize,
    /// H.264 `configure` calls.
    pub configure_calls: usize,
    /// HEVC `configureHevc` calls.
    pub hevc_configure_calls: usize,
    /// The H.264 plan the session asked for.
    pub plan: Option<SurfacePlan>,
    /// The HEVC plan the session asked for.
    pub hevc_plan: Option<HevcSurfacePlan>,
    /// `(words, fence)` for every accepted submit.
    pub submits: Vec<(usize, u32)>,
    /// `input[0..276]` at the last submit — the `nvdec_hevc_pic_s` the session
    /// handed the engine. (On the H.264 path these are the first 276 bytes of
    /// the 764-byte setup.)
    pub setup_bytes: Vec<u8>,
    /// `push[..words]` at the last submit — the method dwords.
    pub push_words: Vec<u32>,
    pub ce_calls: Vec<CeDetileRequest>,
    /// Current fence value.
    pub fence_value: u32,
}

/// The HEVC address table `tools/oracle/oracle.c:194-203` uses.
///
/// The plug-in computes these from its allocations ([`crate::handoff::hevc_addrs`]);
/// a test double may pick any 64 KiB-aligned values. The oracle's are used here
/// so a test can compare the method stream with `tests/data/hevc_oracle.golden`
/// word for word.
pub mod hevc_oracle_va {
    /// `a.in_va`.
    pub const IN: u64 = 0x2b00_0000_00;
    /// `a.coloc_va`.
    pub const COLOC: u64 = 0x2b00_4000_00;
    /// `a.filter_va`.
    pub const FILTER: u64 = 0x2b00_c000_00;
    /// `a.misc_va`.
    pub const MISC: u64 = 0x2b01_0000_00;
    /// `a.surface_va[0]`.
    pub const SURFACES: u64 = 0x2c00_0000_00;
}

/// [`hevc_oracle_va`] packed into an [`nvgsp_video::hevc::Addrs`].
pub fn oracle_hevc_addrs(plan: &HevcSurfacePlan) -> hevc::Addrs {
    let mut a = hevc::Addrs {
        in_va: hevc_oracle_va::IN,
        coloc_va: hevc_oracle_va::COLOC,
        filter_va: hevc_oracle_va::FILTER,
        misc_va: hevc_oracle_va::MISC,
        subch: crate::handoff::SUBCHANNEL,
        obj_class: crate::handoff::OBJECT_CLASS,
        ..hevc::Addrs::default()
    };
    for i in 0..crate::handoff::HEVC_SURFACES {
        a.surface_va[i] = hevc_oracle_va::SURFACES + plan.surface_stride * i as u64;
    }
    a
}

/// The NVDEC client, without hardware.
pub struct MockEngine {
    /// Observations, shared with the test.
    pub log: Rc<RefCell<EngineLog>>,
    pub open_ok: bool,
    pub configure_ok: bool,
    pub configure_hevc_ok: bool,
    pub submit_ok: bool,
    pub ce_ok: bool,
    /// Set the fence to `fence` inside `submit` (the normal case).
    pub fence_after_submit: bool,
    pub input: Vec<u8>,
    pub push: Vec<u32>,
    pub addrs: Addrs,
    pub hevc_addrs: hevc::Addrs,
    pub surfaces: Vec<Vec<u8>>,
    pub surface_stride: u64,
}

impl Default for MockEngine {
    fn default() -> Self {
        Self {
            log: Rc::new(RefCell::new(EngineLog::default())),
            open_ok: true,
            configure_ok: true,
            configure_hevc_ok: true,
            submit_ok: true,
            ce_ok: false,
            fence_after_submit: true,
            input: vec![0u8; INPUT_BYTES as usize],
            push: vec![0u32; (PUSH_BYTES / 4) as usize],
            addrs: Addrs::default(),
            hevc_addrs: hevc::Addrs::default(),
            surfaces: Vec::new(),
            surface_stride: 0,
        }
    }
}

impl MockEngine {
    /// A client that opens, configures, submits and fences successfully.
    pub fn new() -> Self {
        Self::default()
    }

    /// A client that records into `log`.
    pub fn with_log(log: Rc<RefCell<EngineLog>>) -> Self {
        Self {
            log,
            ..Self::default()
        }
    }

    /// Write `data` into surface `index` (a stand-in for the decoded picture).
    pub fn fill_surface(&mut self, index: usize, data: &[u8]) {
        if let Some(s) = self.surfaces.get_mut(index) {
            let n = s.len().min(data.len());
            s[..n].copy_from_slice(&data[..n]);
        }
    }

    /// The fence value the last submit used.
    pub fn last_fence(&self) -> Option<u32> {
        self.log.borrow().submits.last().map(|(_, f)| *f)
    }
}

impl Engine for MockEngine {
    fn open(&mut self) -> bool {
        self.log.borrow_mut().opens += 1;
        self.open_ok
    }

    fn input(&mut self) -> &mut [u8] {
        &mut self.input
    }

    fn push(&mut self) -> &mut [u32] {
        &mut self.push
    }

    fn configure_h264(&mut self, plan: &SurfacePlan) -> bool {
        self.log.borrow_mut().configure_calls += 1;
        if !self.configure_ok {
            return false;
        }
        self.log.borrow_mut().plan = Some(*plan);
        self.surface_stride = plan.surface_stride;
        self.addrs = h264_addrs(plan, 0x1_0000_0000, 0x2000_0000, 0x2c00_0000);
        self.surfaces = (0..crate::format::SURFACE_COUNT)
            .map(|_| vec![0u8; plan.surface_stride as usize])
            .collect();
        true
    }

    fn addrs(&self) -> Addrs {
        self.addrs
    }

    fn configure_hevc(&mut self, plan: &HevcSurfacePlan) -> bool {
        self.log.borrow_mut().hevc_configure_calls += 1;
        if !self.configure_hevc_ok {
            return false;
        }
        self.log.borrow_mut().hevc_plan = Some(*plan);
        if self.hevc_addrs == hevc::Addrs::default() {
            // First HEVC configuration: place the buffers at the oracle's VAs
            // so the method stream is comparable with the C golden.
            self.hevc_addrs = oracle_hevc_addrs(plan);
        }
        self.surface_stride = plan.surface_stride;
        self.surfaces = (0..crate::format::HEVC_SURFACE_COUNT)
            .map(|_| vec![0u8; plan.surface_stride as usize])
            .collect();
        true
    }

    fn hevc_addrs(&self) -> hevc::Addrs {
        self.hevc_addrs
    }

    fn surface(&self, index: i32) -> Option<&[u8]> {
        if index < 0 {
            return None;
        }
        self.surfaces.get(index as usize).map(|s| s.as_slice())
    }

    fn submit(&mut self, words: usize, fence: u32) -> bool {
        if !self.submit_ok {
            return false;
        }
        let mut log = self.log.borrow_mut();
        log.submits.push((words, fence));
        log.setup_bytes =
            self.input[..crate::format::HEVC_PIC_SETUP_BYTES.min(self.input.len())].to_vec();
        log.push_words = self.push[..words.min(self.push.len())].to_vec();
        if self.fence_after_submit {
            log.fence_value = fence;
        }
        true
    }

    fn ce_detile(&mut self, request: &CeDetileRequest) -> bool {
        self.log.borrow_mut().ce_calls.push(*request);
        self.ce_ok
    }

    fn fence(&self) -> u32 {
        self.log.borrow().fence_value
    }
}
