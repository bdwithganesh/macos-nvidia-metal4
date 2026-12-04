//! The fault injector itself: ordinal selection, stickiness, and how an
//! injected `IOReturn` maps onto each trait signature.

mod support;

use nvgsp_reset::hw::{
    Booter, Clock, Gpu, HardwareReset, Mmio, Pcie, PollReport, RestoreOutcome, Rpc, VramStore,
};
use nvgsp_reset::mocks::{Fault, Method, Rig};
use nvgsp_reset::{CallId, Event, IoReturn};
use support::*;

#[test]
fn a_fault_fires_on_exactly_its_ordinal_call() {
    let mut rig = Rig::new();
    rig.faults.fail_nth(Method::Write32, 2, IoReturn::Timeout);

    assert!(rig.mmio.write32(0x100, 1));
    assert!(!rig.mmio.write32(0x100, 2));
    assert!(rig.mmio.write32(0x100, 3));

    assert_eq!(rig.faults.calls(Method::Write32), 3);
    assert_eq!(rig.faults.hits(Method::Write32), 1);
    assert_eq!(
        rig.faults.delivered(),
        vec![nvgsp_reset::FaultRule {
            method: Method::Write32,
            nth: 2,
            fault: Fault::Error(IoReturn::Timeout),
        }]
    );
    // The event still carries the effective value, and the injection is
    // visible in the same ordered log.
    assert_eq!(
        rig.events(),
        vec![
            Event::Write32 {
                offset: 0x100,
                value: 1,
                ok: true
            },
            Event::Fault {
                method: Method::Write32,
                fault: Fault::Error(IoReturn::Timeout)
            },
            Event::Write32 {
                offset: 0x100,
                value: 2,
                ok: false
            },
            Event::Write32 {
                offset: 0x100,
                value: 3,
                ok: true
            },
        ]
    );
}

#[test]
fn an_ordinal_past_the_end_never_fires() {
    let mut rig = Rig::new();
    rig.faults.fail_nth(Method::Write32, 5, IoReturn::IoError);
    assert!(rig.mmio.write32(0, 1));
    assert!(rig.mmio.write32(0, 2));
    assert_eq!(rig.faults.calls(Method::Write32), 2);
    assert_eq!(rig.faults.hits(Method::Write32), 0);
    assert!(rig.faults.delivered().is_empty());
}

#[test]
fn a_hang_is_sticky_from_its_call_on() {
    let mut rig = Rig::new();
    rig.faults.hang_from(Method::PollStatus, 2);

    let phases: Vec<PollReport> = (0..4).map(|_| rig.gpu.poll_status()).collect();
    assert_eq!(
        phases,
        vec![
            PollReport {
                phase: 33,
                init_done: true
            },
            PollReport {
                phase: 27,
                init_done: false
            },
            PollReport {
                phase: 27,
                init_done: false
            },
            PollReport {
                phase: 27,
                init_done: false
            },
        ]
    );
    assert_eq!(rig.faults.hits(Method::PollStatus), 3);
    assert_eq!(fault_events(&rig.events(), Method::PollStatus), 3);
}

#[test]
fn error_codes_survive_every_signature_that_has_one() {
    let mut rig = Rig::new();
    rig.faults
        .fail_nth(Method::MapBar0, 1, IoReturn::NoMemory)
        .fail_nth(Method::Read32, 1, IoReturn::Timeout)
        .fail_nth(Method::UserRpc, 1, IoReturn::IoError)
        .fail_nth(Method::SrCtrl, 1, IoReturn::NotReady)
        .fail_nth(Method::Restore, 1, IoReturn::NoMemory)
        .fail_nth(Method::ExecuteBooterUnload, 1, IoReturn::Timeout)
        .fail_nth(Method::StageSrBuffers, 1, IoReturn::NoMemory)
        .fail_nth(Method::Flr, 1, IoReturn::IoError)
        .fail_nth(Method::PollStatus, 1, IoReturn::Timeout)
        .fail_nth(Method::ModesetHead0, 1, IoReturn::IoError)
        .fail_nth(Method::EnterDelayed, 1, IoReturn::NoResources);

    assert!(!rig.mmio.map_bar0());
    assert!(rig.mmio.read32(0x40).is_none());
    let reply = rig.rpc.user_rpc(76, &[]);
    assert_eq!(reply.status, IoReturn::IoError);
    assert_eq!(reply.result, u32::MAX);
    assert_eq!(rig.rpc.sr_ctrl(1, 2, 3, &[]), IoReturn::NotReady.raw());
    assert_eq!(
        rig.vram.restore(false),
        RestoreOutcome {
            restored: false,
            skipped: 0
        }
    );
    let booter = rig.booter.execute_booter_unload(0);
    assert!(!booter.ok);
    assert_eq!(booter.mailbox0, IoReturn::Timeout.raw());
    assert!(rig.booter.stage_sr_buffers(&plan()).is_none());
    assert_eq!(
        rig.pcie.flr(),
        HardwareReset {
            applied: true,
            done: false,
            vendor_ok: false,
            bar_ok: false
        }
    );
    let poll = rig.gpu.poll_status();
    assert_eq!(poll.phase, 27);
    assert!(!poll.init_done);
    assert_eq!(rig.gpu.modeset_head0(), IoReturn::IoError.raw());
    assert!(!rig.clock.enter_delayed(CallId::AutoReset, 0));
}

#[test]
fn a_hung_rpc_surfaces_as_timeout() {
    let mut rig = Rig::new();
    rig.faults.hang_from(Method::UserRpc, 1);
    let reply = rig.rpc.user_rpc(76, &[]);
    // The driver's own `waitRpcSlotLocked(6000)` would time the call out; the
    // injector hands that same code back instead of blocking.
    assert_eq!(reply.status, IoReturn::Timeout);
    assert_eq!(reply.result, u32::MAX);
    assert_eq!(rig.faults.hits(Method::UserRpc), 1);
}

#[test]
fn a_failed_read_has_no_read_event_and_a_hung_read_stays_at_zero() {
    let mut rig = Rig::new();
    rig.faults.fail_nth(Method::Read32, 1, IoReturn::Timeout);
    assert!(rig.mmio.read32(0x40).is_none());
    assert_eq!(
        rig.events(),
        vec![Event::Fault {
            method: Method::Read32,
            fault: Fault::Error(IoReturn::Timeout)
        }]
    );

    let mut rig = Rig::new();
    rig.faults.hang_from(Method::Read32, 1);
    assert_eq!(rig.mmio.read32(0x40), Some(0));
    assert_eq!(
        rig.events(),
        vec![
            Event::Fault {
                method: Method::Read32,
                fault: Fault::Hang
            },
            Event::Read32 {
                offset: 0x40,
                value: 0
            },
        ]
    );
}

#[test]
fn the_shared_table_reaches_calls_made_inside_another_mock_method() {
    // `saveVramLocked` drains the engines itself; a fault on `drain_engines`
    // must reach that nested call, not only a direct trait call.
    let mut rig = Rig::new();
    rig.faults
        .fail_nth(Method::DrainEngines, 1, IoReturn::Timeout);
    rig.vram.drain_ok = true;
    // needGr = false: the failed drain is not fatal for the client-only copy.
    assert!(rig.vram.save(false, true));
    assert_eq!(rig.faults.hits(Method::DrainEngines), 1);
    assert!(rig.events().contains(&Event::Save {
        need_gr: false,
        client_only: true,
        ok: true
    }));

    // needGr = true: the same failed drain is fatal.
    let mut rig = Rig::new();
    rig.faults
        .fail_nth(Method::DrainEngines, 1, IoReturn::Timeout);
    assert!(!rig.vram.save(true, false));
}

#[test]
fn every_method_is_named_and_addressable() {
    use std::collections::BTreeSet;
    let mut names = BTreeSet::new();
    let mut methods = BTreeSet::new();
    for method in Method::ALL {
        assert!(!method.name().is_empty());
        assert!(names.insert(method.name()), "duplicate name {:?}", method);
        assert!(methods.insert(*method), "duplicate method {:?}", method);
        let faults = nvgsp_reset::Faults::default();
        faults.fail_nth(*method, 1, IoReturn::IoError);
        assert_eq!(faults.rules().len(), 1);
        assert_eq!(faults.rules()[0].method, *method);
    }
    assert_eq!(Method::ALL.len(), 37);
}
