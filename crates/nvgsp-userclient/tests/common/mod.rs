//! Shared call builders for the integration tests.
#![allow(dead_code)]

use nvgsp_userclient::call::StructInput;
use nvgsp_userclient::{Call, ClientState};

/// Administrator, driver present, reset generation 7, package mapped.
pub fn admin_state() -> ClientState {
    ClientState {
        package_mapped: true,
        generation_at_open: 7,
        driver_generation: 7,
        ..ClientState::administrator()
    }
}

/// Normal (non-root) client in the same epoch.
pub fn normal_state() -> ClientState {
    ClientState {
        privilege: nvgsp_userclient::Privilege::Normal,
        ..admin_state()
    }
}

/// The smallest call that a handler accepts with the default state.
///
/// Every selector is covered, so `for selector in 0..51` can be used to assert
/// that a well-formed call is never rejected by the gates.
pub fn valid_call(selector: u32) -> Call {
    match selector {
        0 => Call::new(0).scalars(&[32]).unwrap(),
        1 | 2 => Call::new(selector),
        3 | 4 => Call::new(selector).scalars(&[1]).unwrap(),
        5 | 6 => Call::new(selector)
            .struct_in(StructInput::inline(4))
            .scalar_out(1),
        7 => Call::new(7).scalar_out(2),
        8 => Call::new(8).scalars(&[0, 4]).unwrap().struct_out(16),
        9 => Call::new(9).scalars(&[0, 1]).unwrap(),
        10 => Call::new(10)
            .struct_in(StructInput::inline(8))
            .struct_out(16),
        11 => Call::new(11).scalars(&[0, 4, 0]).unwrap().struct_out(16),
        12 => Call::new(12).struct_in(StructInput::inline(8)),
        13 => Call::new(13).scalars(&[0, 0]).unwrap().struct_out(64),
        14 | 16 => Call::new(selector).scalar_out(1),
        15 => Call::new(15),
        17 => Call::new(17)
            .struct_in(StructInput::inline(8))
            .scalar_out(1),
        18 => Call::new(18).scalars(&[0, 100]).unwrap().scalar_out(1),
        19 => Call::new(19),
        20 => Call::new(20).scalars(&[0, 0, 0, 0]).unwrap(),
        21 => Call::new(21)
            .scalars(&[0])
            .unwrap()
            .struct_in(StructInput::inline(16))
            .scalar_out(1),
        22 => Call::new(22).scalars(&[4096, 0]).unwrap().scalar_out(2),
        23 => Call::new(23).scalars(&[1]).unwrap(),
        24 => Call::new(24).scalars(&[1, 0, 0]).unwrap(),
        25 => Call::new(25).scalars(&[0, 0]).unwrap(),
        26 => Call::new(26).scalar_out(3),
        27 => Call::new(27).scalars(&[1, 0, 1, 1, 1, 1]).unwrap(),
        28 => Call::new(28),
        29 => Call::new(29).scalars(&[0, 100]).unwrap().scalar_out(1),
        30 => Call::new(30).scalars(&[0]).unwrap().scalar_out(2),
        31 => Call::new(31).scalars(&[0, 0, 100]).unwrap().scalar_out(1),
        32 => Call::new(32),
        33 => Call::new(33)
            .scalars(&[0, 4096, 0, 0])
            .unwrap()
            .scalar_out(1),
        34 => Call::new(34).scalars(&[0; 10]).unwrap().scalar_out(1),
        35 => Call::new(35).scalars(&[0]).unwrap(),
        36 => Call::new(36).scalar_out(1),
        37 => Call::new(37).scalar_out(1),
        38 => Call::new(38).scalars(&[1]).unwrap().scalar_out(2),
        39 => Call::new(39).scalars(&[0]).unwrap(),
        40 => Call::new(40).scalars(&[0]).unwrap().scalar_out(1),
        41 => Call::new(41).scalars(&[4096]).unwrap().scalar_out(3),
        42 => Call::new(42).scalars(&[0]).unwrap().scalar_out(3),
        43 => Call::new(43)
            .struct_in(StructInput::inline(80))
            .struct_out(288),
        44 => Call::new(44).scalars(&[0]).unwrap().scalar_out(3),
        45 => Call::new(45).scalars(&[0]).unwrap().scalar_out(3),
        46 => Call::new(46).scalar_out(3),
        47 => Call::new(47).scalars(&[0, 0]).unwrap().scalar_out(3),
        48 => Call::new(48).scalars(&[0, 0]).unwrap().scalar_out(3),
        49 => Call::new(49)
            .struct_in(StructInput::inline(16))
            .struct_out(8),
        50 => Call::new(50)
            .struct_in(StructInput::inline(8))
            .struct_out(24)
            .with_struct_in_head([1, 0, 0, 0, 0, 0, 0, 0]),
        other => panic!("no baseline call for selector {other}"),
    }
}
