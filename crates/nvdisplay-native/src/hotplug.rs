//! Hotplug state machine: register -> poll/event -> EDID re-read -> notify ->
//! retrain request.
//!
//! Two halves of the C++ are modelled together because they share the state
//! that decides an action:
//!
//! * `NVGspControl::pollDisplayHotplug` (0.180.146-0.180.154) - the 300 ms
//!   connect poll, the "only a failed AUX transaction counts" rule, the
//!   3-sample unplug debounce, the once-per-second EDID retry, and the `0x77`
//!   lane-status gate. No link or head writes happen here; WindowServer drives
//!   the retrain through `setMode`.
//! * `NVGspControl::deliverHotplug` - the GSP event path. A plug re-reads the
//!   EDID and runs `modesetHead0` only when the DPCD lane status is **not**
//!   `0x77/0x77`; a locked link is never retrained.
//! * `NVDisplay::onHotplug`/`edidCallout`/`registerHotplug` - drop the cached
//!   EDID, raise the IOFB connect interrupt, retry registration every 2 s
//!   (bounded at 600 polls), and notify immediately on an unplug-only event so
//!   WindowServer drops a dead display.

/// Connect-poll period (`startHotplugPoll`).
pub const POLL_INTERVAL_MS: u32 = 300;
/// One AUX retry after a `NoDevice` sample, then the sample counts.
pub const AUX_RETRY_DELAY_MS: u32 = 20;
/// Failed samples (each already retried once) before an unplug is declared.
pub const ABSENT_SAMPLES: u32 = 3;
/// Known-present EDID retry cadence: every third poll, about once a second.
pub const EDID_RETRY_POLLS: u32 = 3;
/// NVDisplay's `edidCallout` retry period.
pub const EDID_RETRY_MS: u32 = 2000;
/// NVDisplay's registration poll bound (`fEdidPolls < 600`).
pub const MAX_REGISTER_POLLS: u32 = 600;
/// DPCD 0x202 lane-status value of a trained link.
pub const LANE_STATUS_LOCKED: u8 = 0x77;

/// One poll sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkSample {
    /// AUX read succeeded and DPCD 0x202 is `0x77/0x77`.
    Locked {
        /// Display id (`dpDisplay()`, 0x200 on this machine).
        display: u32,
    },
    /// AUX read succeeded but the lanes are not both `0x77`.
    Unlocked {
        /// Display id.
        display: u32,
        /// The raw DPCD 0x202 pair that was read.
        lanes: [u8; 2],
    },
    /// RM answered and the AUX transaction failed (`kIOReturnNoDevice`).
    NoDevice,
    /// The transport refused or timed out; not evidence of absence.
    TransportError,
}

/// An action the caller must perform, in the order returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Drop the cached EDID and the parsed timing table.
    ClearEdid,
    /// Re-read the EDID for this display id (cached in NVGspControl).
    ReadEdid(u32),
    /// Run the modeset/retrain path (only for an unlocked plug).
    RequestRetrain,
    /// Raise the IOFB connect interrupt for this display id (0 = unplug).
    Notify(u32),
    /// Re-run the AUX read after this delay before counting the sample.
    RetryAuxAfter(u32),
    /// Start or keep the 300 ms connect poll.
    ArmPoll,
}

/// Up to four ordered actions from one input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effects {
    actions: [Action; 4],
    len: u8,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            actions: [Action::ArmPoll; 4],
            len: 0,
        }
    }
}

impl Effects {
    fn none() -> Self {
        Self::default()
    }

    fn push(&mut self, action: Action) {
        if (self.len as usize) < self.actions.len() {
            self.actions[self.len as usize] = action;
            self.len += 1;
        }
    }

    /// Actions in order.
    pub fn iter(&self) -> impl Iterator<Item = Action> + '_ {
        self.actions[..self.len as usize].iter().copied()
    }

    /// Number of actions.
    pub fn len(&self) -> usize {
        self.len as usize
    }

    /// No actions.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The first action equal to `action`.
    pub fn contains(&self, action: Action) -> bool {
        self.iter().any(|a| a == action)
    }

    /// The first action, if any.
    pub fn first(&self) -> Option<Action> {
        self.iter().next()
    }
}

/// `true` for a trained DP link: both DPCD 0x202 bytes are `0x77`.
pub fn lanes_locked(lanes: [u8; 2]) -> bool {
    lanes == [LANE_STATUS_LOCKED, LANE_STATUS_LOCKED]
}

/// The state machine. All counters are diagnostic and mirror the properties
/// NVDisplay/NVGspControl publish (`NVDisplay-hotplugs`,
/// `NVGspControl-hotplug-poll-count`, `-poll-skips`, ...).
#[derive(Clone, Copy, Debug, Default)]
pub struct HotplugMachine {
    /// `fHotplugRegistered`: the callback or the poll is live.
    pub registered: bool,
    /// `fHotplugTries`.
    pub register_attempts: u32,
    /// `startHotplugPoll` succeeded.
    pub poll_armed: bool,
    /// First accepted sample seen (the C++ baseline snapshot).
    pub seen: bool,
    /// `hotplugPollMask_`: debounced present display id, 0 when absent.
    pub present_mask: u32,
    /// `hotplugPollZero_`: consecutive failed samples.
    pub zero_samples: u32,
    /// `hotplugPollEdidPending_`.
    pub edid_pending: bool,
    /// `hotplugPollRetry_`.
    pub edid_retry: u32,
    /// `hotplugPollCount_`.
    pub polls: u32,
    /// `hotplugPollSkips_`.
    pub skips: u32,
    /// `hotplugPollUnplug` events.
    pub unplugs: u32,
    /// `hotplugPollPlug` events.
    pub plugs: u32,
    /// Retrain requests issued (event path, unlocked link only).
    pub retrains: u32,
    /// Connect interrupts raised.
    pub notifications: u32,
    /// EDID reads requested.
    pub edid_reads: u32,
    /// Last decoded DPCD 0x202 pair, when a sample was accepted.
    pub last_lanes: Option<[u8; 2]>,
    /// Last accepted AUX sample was present.
    pub last_aux: Option<bool>,
}

impl HotplugMachine {
    /// `registerHotplug`/`armHotplug` outcome.
    ///
    /// NVGspControl reports success when either the GSP event client or the
    /// poll is working; a failed registration is retried from the EDID callout.
    pub fn on_register(&mut self, event_ok: bool, poll_ok: bool) -> Effects {
        let mut fx = Effects::none();
        if poll_ok && !self.poll_armed {
            self.poll_armed = true;
            fx.push(Action::ArmPoll);
        }
        if self.registered {
            return fx;
        }
        self.register_attempts += 1;
        self.registered = event_ok || poll_ok;
        fx
    }

    /// When to retry a failed registration, matching the 2 s callout and the
    /// 600-poll bound. `None` once registered or after the bound.
    pub fn next_register_retry_ms(&self) -> Option<u32> {
        if self.registered || self.register_attempts >= MAX_REGISTER_POLLS {
            None
        } else {
            Some(EDID_RETRY_MS)
        }
    }

    /// A first connect-poll sample.
    pub fn poll(&mut self, sample: LinkSample) -> Effects {
        self.handle_sample(sample, true)
    }

    /// The retried sample after `Action::RetryAuxAfter`: `NoDevice` now counts
    /// as an absent sample instead of requesting another retry.
    pub fn poll_after_retry(&mut self, sample: LinkSample) -> Effects {
        self.handle_sample(sample, false)
    }

    fn handle_sample(&mut self, sample: LinkSample, allow_retry: bool) -> Effects {
        let mut fx = Effects::none();
        let (aux, display, lanes) = match sample {
            LinkSample::TransportError => {
                // 0.180.154: NotReady/Busy/IOError are not evidence of absence.
                self.skips += 1;
                return fx;
            }
            LinkSample::NoDevice if allow_retry => {
                fx.push(Action::RetryAuxAfter(AUX_RETRY_DELAY_MS));
                return fx;
            }
            LinkSample::NoDevice => (false, 0, None),
            LinkSample::Locked { display } => (true, display, Some([0x77, 0x77])),
            LinkSample::Unlocked { display, lanes } => (true, display, Some(lanes)),
        };
        self.polls += 1;
        self.last_aux = Some(aux);
        if let Some(l) = lanes {
            self.last_lanes = Some(l);
        }
        if !self.seen {
            self.seen = true;
            self.present_mask = if aux { display } else { 0 };
            return fx;
        }
        if !aux {
            if self.present_mask != 0 {
                self.zero_samples += 1;
                if self.zero_samples >= ABSENT_SAMPLES {
                    self.present_mask = 0;
                    self.zero_samples = 0;
                    self.edid_pending = false;
                    self.edid_retry = 0;
                    self.unplugs += 1;
                    self.notifications += 1;
                    fx.push(Action::ClearEdid);
                    fx.push(Action::Notify(0));
                }
            }
            return fx;
        }
        self.zero_samples = 0;
        if self.present_mask == 0 {
            // Sink is back: re-read the EDID, then tell the display pipe.
            self.present_mask = display;
            self.edid_pending = false;
            self.edid_retry = 0;
            self.plugs += 1;
            self.edid_reads += 1;
            self.notifications += 1;
            fx.push(Action::ReadEdid(display));
            fx.push(Action::Notify(display));
        } else if self.edid_pending {
            self.edid_retry += 1;
            if self.edid_retry % EDID_RETRY_POLLS == 0 {
                self.edid_reads += 1;
                fx.push(Action::ReadEdid(display));
            }
        }
        fx
    }

    /// Feed the result of an `Action::ReadEdid` back in.
    ///
    /// A failed read keeps the pending flag so the poll retries about once a
    /// second; a successful retry notifies the display pipe a second time so it
    /// picks up the fresh timings.
    pub fn on_edid_result(&mut self, ok: bool) -> Effects {
        let mut fx = Effects::none();
        if ok {
            if self.edid_pending {
                self.edid_pending = false;
                if self.present_mask != 0 {
                    self.notifications += 1;
                    fx.push(Action::Notify(self.present_mask));
                }
            }
        } else {
            self.edid_pending = true;
        }
        fx
    }

    /// A GSP event-path plug (`deliverHotplug`).
    ///
    /// Order matches the C++: re-read the EDID, retrain only when the lane
    /// status is not `0x77/0x77`, then call the display pipe.
    pub fn event_plug(&mut self, display: u32, lanes: [u8; 2]) -> Effects {
        let mut fx = Effects::none();
        self.seen = true;
        self.present_mask = display;
        self.zero_samples = 0;
        self.edid_pending = false;
        self.edid_retry = 0;
        self.last_lanes = Some(lanes);
        self.last_aux = Some(true);
        self.plugs += 1;
        self.edid_reads += 1;
        self.notifications += 1;
        fx.push(Action::ReadEdid(display));
        if !lanes_locked(lanes) {
            self.retrains += 1;
            fx.push(Action::RequestRetrain);
        }
        fx.push(Action::Notify(display));
        fx
    }

    /// A GSP event-path unplug.
    ///
    /// NVDisplay raises the connect interrupt immediately (0.180.147) because
    /// an unplug leaves no EDID to fetch, so the callout would never notify.
    pub fn event_unplug(&mut self, _display: u32) -> Effects {
        let mut fx = Effects::none();
        self.present_mask = 0;
        self.zero_samples = 0;
        self.edid_pending = false;
        self.edid_retry = 0;
        self.last_aux = Some(false);
        self.unplugs += 1;
        self.notifications += 1;
        fx.push(Action::ClearEdid);
        fx.push(Action::Notify(0));
        fx
    }

    /// `registerHotplug` through the platform boundary.
    ///
    /// NVGspControl reports success when either the event client or the poll is
    /// live; the caller cannot tell which, so both flags take the result.
    pub fn register(&mut self, gsp: &mut impl crate::shim::GspPlatform) -> Effects {
        let ok = gsp.hotplug_register().is_success();
        self.on_register(ok, ok)
    }

    /// A poll sample with an explicit lane pair (the raw DPCD bytes), so the
    /// "don't retrain a locked link" rule is exercised on real values.
    pub fn poll_lanes(&mut self, display: u32, lanes: [u8; 2]) -> Effects {
        if lanes_locked(lanes) {
            self.poll(LinkSample::Locked { display })
        } else {
            self.poll(LinkSample::Unlocked { display, lanes })
        }
    }

    /// `true` when the last accepted sample had a trained link.
    pub fn last_link_locked(&self) -> bool {
        self.last_lanes.map(lanes_locked).unwrap_or(false)
    }

    /// `true` when the machine would ask for a retrain on a plug now.
    ///
    /// This is the same predicate as [`Self::event_plug`], exposed for callers
    /// that already re-read the EDID themselves.
    pub fn retrain_needed(&self) -> bool {
        match self.last_lanes {
            Some(lanes) => !lanes_locked(lanes),
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Return;
    use crate::shim::mock::MockGsp;

    const D: u32 = 0x200; // dpDisplay() on this machine

    fn collect(fx: Effects) -> std::vec::Vec<Action> {
        fx.iter().collect()
    }

    #[test]
    fn register_through_the_platform_boundary() {
        let mut gsp = MockGsp::default();
        let mut m = HotplugMachine::default();
        let fx = m.register(&mut gsp);
        assert_eq!(collect(fx), vec![Action::ArmPoll]);
        assert!(m.registered);
        assert_eq!(gsp.hotplug_calls, 1);

        let mut gsp = MockGsp {
            hotplug_register: Return::NotReady,
            ..MockGsp::default()
        };
        let mut m = HotplugMachine::default();
        let fx = m.register(&mut gsp);
        assert!(fx.is_empty());
        assert!(!m.registered);
        assert_eq!(m.next_register_retry_ms(), Some(EDID_RETRY_MS));
    }

    #[test]
    fn link_lock_rule() {
        assert!(lanes_locked([0x77, 0x77]));
        assert!(!lanes_locked([0x77, 0x76]));
        assert!(!lanes_locked([0x00, 0x00]));
    }

    #[test]
    fn register_event_or_poll() {
        let mut m = HotplugMachine::default();
        assert_eq!(m.next_register_retry_ms(), Some(EDID_RETRY_MS));
        let fx = m.on_register(false, false);
        assert!(fx.is_empty());
        assert!(!m.registered);
        assert_eq!(m.register_attempts, 1);
        assert_eq!(m.next_register_retry_ms(), Some(EDID_RETRY_MS));

        // Event client fails but the poll works: registration reports success
        // and the poll is armed.
        let fx = m.on_register(false, true);
        assert_eq!(collect(fx), vec![Action::ArmPoll]);
        assert!(m.registered && m.poll_armed);
        assert_eq!(m.next_register_retry_ms(), None);

        // Already registered: a second call does nothing.
        let fx = m.on_register(true, true);
        assert!(fx.is_empty());
        assert_eq!(m.register_attempts, 2);
    }

    #[test]
    fn registration_retry_is_bounded() {
        let mut m = HotplugMachine::default();
        for _ in 0..MAX_REGISTER_POLLS {
            m.on_register(false, false);
        }
        assert!(!m.registered);
        assert_eq!(m.register_attempts, MAX_REGISTER_POLLS);
        assert_eq!(m.next_register_retry_ms(), None);
    }

    #[test]
    fn baseline_sample_is_silent() {
        let mut m = HotplugMachine::default();
        let fx = m.poll(LinkSample::Locked { display: D });
        assert!(fx.is_empty());
        assert!(m.seen);
        assert_eq!(m.present_mask, D);
        assert_eq!(m.polls, 1);
        assert_eq!(m.notifications, 0);
    }

    #[test]
    fn stable_present_samples_are_silent() {
        let mut m = HotplugMachine::default();
        m.poll(LinkSample::Locked { display: D });
        for _ in 0..5 {
            assert!(m.poll(LinkSample::Locked { display: D }).is_empty());
        }
        assert_eq!(m.plugs, 0);
        assert_eq!(m.unplugs, 0);
    }

    #[test]
    fn no_device_retries_once_then_counts() {
        let mut m = HotplugMachine::default();
        m.poll(LinkSample::Locked { display: D });
        let fx = m.poll(LinkSample::NoDevice);
        assert_eq!(collect(fx), vec![Action::RetryAuxAfter(20)]);
        assert_eq!(m.zero_samples, 0); // nothing counted yet
        let fx = m.poll_after_retry(LinkSample::NoDevice);
        assert!(fx.is_empty());
        assert_eq!(m.zero_samples, 1);
        assert_eq!(m.polls, 2); // the retry counted, the first sample did not
    }

    #[test]
    fn transport_errors_are_skipped_not_unplugs() {
        let mut m = HotplugMachine::default();
        m.poll(LinkSample::Locked { display: D });
        for _ in 0..10 {
            assert!(m.poll(LinkSample::TransportError).is_empty());
        }
        assert_eq!(m.skips, 10);
        assert_eq!(m.zero_samples, 0);
        assert_eq!(m.present_mask, D);
        assert_eq!(m.unplugs, 0);
        // A NoDevice still retries once even after skips.
        assert_eq!(
            collect(m.poll(LinkSample::NoDevice)),
            vec![Action::RetryAuxAfter(AUX_RETRY_DELAY_MS)]
        );
    }

    #[test]
    fn unplug_needs_three_failed_samples() {
        let mut m = HotplugMachine::default();
        m.poll(LinkSample::Locked { display: D });
        for i in 1..=ABSENT_SAMPLES {
            let fx = m.poll_after_retry(LinkSample::NoDevice);
            if i < ABSENT_SAMPLES {
                assert!(fx.is_empty(), "sample {i} must not unplug");
                assert_eq!(m.present_mask, D);
            } else {
                assert_eq!(collect(fx), vec![Action::ClearEdid, Action::Notify(0)]);
                assert_eq!(m.present_mask, 0);
                assert_eq!(m.unplugs, 1);
                assert_eq!(m.notifications, 1);
            }
        }
        // A fourth failed sample is silent: the mask is already 0.
        assert!(m.poll_after_retry(LinkSample::NoDevice).is_empty());
        assert_eq!(m.unplugs, 1);
    }

    #[test]
    fn absent_from_the_start_never_reports_an_unplug() {
        let mut m = HotplugMachine::default();
        assert!(m.poll_after_retry(LinkSample::NoDevice).is_empty());
        for _ in 0..5 {
            assert!(m.poll_after_retry(LinkSample::NoDevice).is_empty());
        }
        assert_eq!(m.present_mask, 0);
        assert_eq!(m.unplugs, 0);
    }

    #[test]
    fn replug_reads_edid_and_notifies() {
        let mut m = HotplugMachine::default();
        m.poll(LinkSample::Locked { display: D });
        for _ in 0..3 {
            m.poll_after_retry(LinkSample::NoDevice);
        }
        let fx = m.poll(LinkSample::Locked { display: D });
        assert_eq!(collect(fx), vec![Action::ReadEdid(D), Action::Notify(D)]);
        assert_eq!(m.present_mask, D);
        assert_eq!(m.plugs, 1);
    }

    #[test]
    fn failed_replug_edid_is_retried_once_per_second() {
        let mut m = HotplugMachine::default();
        m.poll(LinkSample::Locked { display: D });
        for _ in 0..3 {
            m.poll_after_retry(LinkSample::NoDevice);
        }
        m.poll(LinkSample::Locked { display: D });
        // The read failed: keep the pending flag.
        assert!(m.on_edid_result(false).is_empty());
        assert!(m.edid_pending);
        // Two present polls: no read.
        assert!(m.poll(LinkSample::Locked { display: D }).is_empty());
        assert!(m.poll(LinkSample::Locked { display: D }).is_empty());
        // Third: retry the read.
        let fx = m.poll(LinkSample::Locked { display: D });
        assert_eq!(collect(fx), vec![Action::ReadEdid(D)]);
        // Success notifies the display pipe again.
        let fx = m.on_edid_result(true);
        assert_eq!(collect(fx), vec![Action::Notify(D)]);
        assert!(!m.edid_pending);
        assert_eq!(m.notifications, 3); // unplug + replug + EDID retry success
    }

    #[test]
    fn successful_edid_does_not_notify_twice() {
        let mut m = HotplugMachine::default();
        m.poll(LinkSample::Locked { display: D });
        for _ in 0..3 {
            m.poll_after_retry(LinkSample::NoDevice);
        }
        m.poll(LinkSample::Locked { display: D });
        assert!(m.on_edid_result(true).is_empty());
        assert_eq!(m.notifications, 2); // unplug + replug
    }

    #[test]
    fn event_plug_retrains_only_an_unlocked_link() {
        let mut m = HotplugMachine::default();
        let fx = m.event_plug(D, [0x77, 0x77]);
        assert_eq!(collect(fx), vec![Action::ReadEdid(D), Action::Notify(D)]);
        assert_eq!(m.retrains, 0);
        assert!(!fx.contains(Action::RequestRetrain));

        let mut m2 = HotplugMachine::default();
        let fx = m2.event_plug(D, [0x77, 0x76]);
        assert_eq!(
            collect(fx),
            vec![
                Action::ReadEdid(D),
                Action::RequestRetrain,
                Action::Notify(D)
            ]
        );
        assert_eq!(m2.retrains, 1);

        let mut m3 = HotplugMachine::default();
        let fx = m3.event_plug(D, [0x00, 0x00]);
        assert!(fx.contains(Action::RequestRetrain));
        assert!(m3.retrain_needed());
    }

    #[test]
    fn event_unplug_notifies_immediately() {
        let mut m = HotplugMachine::default();
        m.event_plug(D, [0x77, 0x77]);
        let fx = m.event_unplug(D);
        assert_eq!(collect(fx), vec![Action::ClearEdid, Action::Notify(0)]);
        assert_eq!(m.present_mask, 0);
        assert_eq!(m.unplugs, 1);
        assert_eq!(m.notifications, 2); // plug + unplug
    }

    #[test]
    fn poll_lanes_keeps_the_raw_pair() {
        let mut m = HotplugMachine::default();
        m.poll_lanes(D, [0x77, 0x77]);
        assert!(m.last_link_locked());
        assert!(!m.retrain_needed());
        m.poll_lanes(D, [0x77, 0x00]);
        assert!(!m.last_link_locked());
        assert!(m.retrain_needed());
        // The poll path never requests a retrain by itself.
        assert_eq!(m.retrains, 0);
        assert_eq!(m.present_mask, D);
    }

    #[test]
    fn event_flow_drives_the_platform_and_host_boundaries() {
        use crate::shim::FramebufferHost;
        use crate::shim::mock::MockHost;

        let mut gsp = MockGsp::default();
        let mut host = MockHost::default();
        let mut machine = HotplugMachine::default();
        assert_eq!(collect(machine.register(&mut gsp)), vec![Action::ArmPoll]);
        assert_eq!(gsp.hotplug_calls, 1);

        // A locked replug: EDID re-read and notify, never a retrain.
        let fx = machine.event_plug(D, [0x77, 0x77]);
        let mut reads = 0;
        for action in fx.iter() {
            match action {
                Action::ReadEdid(display) => {
                    assert_eq!(display, D);
                    reads += 1;
                    // The shim would copy NVGspControl-edid here.
                    host.set_property("NVDisplay-edid-bytes", crate::PropValue::U32(256));
                }
                Action::Notify(display) => {
                    assert_eq!(display, D);
                    if host.connect_interrupt_register(true) {
                        host.raise_connect_interrupt();
                    }
                }
                Action::RequestRetrain => panic!("a locked link must not be retrained"),
                _ => {}
            }
        }
        assert_eq!(reads, 1);
        assert_eq!(host.connect_raised, 1);
        assert_eq!(gsp.set_modes.len(), 0);

        // An unlocked replug asks for a retrain between the read and notify.
        let fx = machine.event_plug(D, [0x77, 0x00]);
        assert_eq!(
            collect(fx),
            vec![
                Action::ReadEdid(D),
                Action::RequestRetrain,
                Action::Notify(D)
            ]
        );
    }

    #[test]
    fn transition_table_is_deterministic() {
        let mut m = HotplugMachine::default();
        // (sample, is_retry, expected action count, present mask after)
        let steps: [(LinkSample, bool, usize, u32); 7] = [
            (LinkSample::Locked { display: D }, false, 0, D),
            (LinkSample::Locked { display: D }, false, 0, D),
            (LinkSample::NoDevice, false, 1, D), // retry request
            (LinkSample::NoDevice, true, 0, D),  // 1 failed
            (LinkSample::NoDevice, false, 1, D), // retry request
            (LinkSample::NoDevice, true, 0, D),  // 2 failed
            (LinkSample::NoDevice, false, 1, D), // retry request
        ];
        for (sample, retry, actions, mask) in steps {
            let fx = if retry {
                m.poll_after_retry(sample)
            } else {
                m.poll(sample)
            };
            assert_eq!(fx.len(), actions);
            assert_eq!(m.present_mask, mask);
        }
        // Third failed sample: unplug.
        let fx = m.poll_after_retry(LinkSample::NoDevice);
        assert_eq!(collect(fx), vec![Action::ClearEdid, Action::Notify(0)]);
        assert_eq!(m.present_mask, 0);
    }
}
