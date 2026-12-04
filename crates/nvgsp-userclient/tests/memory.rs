//! `clientMemoryForType` type classification and mapping outcomes.

use nvgsp_userclient::memory::{
    MAP_ANYWHERE, MAP_WRITE_COMBINE, MAX_MEM_HANDLE, MappedObject, MemoryClass, MemoryEnv,
    MemoryRule, classify, map,
};
use nvgsp_userclient::{IoReturn, MemoryDeny, UserObject};

fn object(cpu_visible_vram: bool) -> Option<UserObject> {
    Some(UserObject { cpu_visible_vram })
}

fn admin_env() -> MemoryEnv {
    MemoryEnv {
        user_object: object(false),
        ..MemoryEnv::administrator()
    }
}

fn deny(type_word: u32, env: &MemoryEnv) -> MemoryDeny {
    map(type_word, env).expect_err("expected a refusal")
}

#[test]
fn type_words_classify_like_the_source() {
    assert_eq!(
        classify(0x1000),
        MemoryClass::UserHandle {
            wide: false,
            handle: 0
        }
    );
    assert_eq!(
        classify(0x1fff),
        MemoryClass::UserHandle {
            wide: false,
            handle: 0xfff
        }
    );
    assert_eq!(classify(0x2000), MemoryClass::Unknown);
    assert_eq!(
        classify(0x4000_0000),
        MemoryClass::UserHandle {
            wide: true,
            handle: 0
        }
    );
    assert_eq!(
        classify(0x7fff_ffff),
        MemoryClass::UserHandle {
            wide: true,
            handle: 0x3fff_ffff
        }
    );
    assert_eq!(classify(0x8000_0000), MemoryClass::Unknown);
    assert_eq!(classify(0xc000_0001), MemoryClass::Unknown);
    assert_eq!(classify(0x8061_5000), MemoryClass::NativeCallerBuffer);
    assert_eq!(classify(0x8061_5001), MemoryClass::NativeAlloc { slot: 0 });
    assert_eq!(classify(0x8061_5040), MemoryClass::NativeAlloc { slot: 63 });
    assert_eq!(classify(0x8061_5041), MemoryClass::Unknown);
    assert_eq!(classify(0), MemoryClass::Package);
    assert_eq!(classify(1), MemoryClass::SharedWindow);
    assert_eq!(classify(2), MemoryClass::Unknown);
}

#[test]
fn user_object_mapping_sets_options() {
    let mapping = map(0x1001, &admin_env()).unwrap();
    assert_eq!(mapping.object, MappedObject::UserObject);
    assert!(mapping.options.anywhere);
    assert!(!mapping.options.write_combine);

    let vram = MemoryEnv {
        user_object: object(true),
        ..admin_env()
    };
    let mapping = map(0x1001, &vram).unwrap();
    assert!(mapping.options.write_combine);
    assert!(mapping.options.anywhere);
    assert_eq!(MAP_ANYWHERE, 0x1);
    assert_eq!(MAP_WRITE_COMBINE, 0x400);
}

#[test]
fn user_object_mapping_requires_a_live_driver_and_a_real_handle() {
    let no_driver = MemoryEnv {
        driver_present: false,
        ..admin_env()
    };
    let refused = deny(0x1001, &no_driver);
    assert_eq!(refused.code, IoReturn::BadArgument);
    assert_eq!(refused.rule, MemoryRule::DriverAbsent);

    // Handle 0 (narrow) and handle 0 (wide) never resolve.
    let refused = deny(0x1000, &admin_env());
    assert_eq!(refused.rule, MemoryRule::UserObjectMissing);
    let refused = deny(0x4000_0000, &admin_env());
    assert_eq!(refused.rule, MemoryRule::UserObjectMissing);

    // memUserDescriptor rejects handle > kMaxMem.
    let refused = deny(0x4000_ffff, &admin_env());
    assert_eq!(refused.code, IoReturn::BadArgument);
    assert_eq!(refused.rule, MemoryRule::UserObjectMissing);

    // The same handle inside the limit but unknown to this client.
    let empty = MemoryEnv {
        user_object: None,
        ..admin_env()
    };
    assert_eq!(deny(0x1001, &empty).rule, MemoryRule::UserObjectMissing);
}

#[test]
fn per_client_objects_are_available_before_the_admin_gate() {
    let normal = MemoryEnv {
        admin: false,
        native_caller_buffer: true,
        native_allocs: 1,
        ..MemoryEnv::default()
    };
    // The narrow/wide object forms need no privilege either.
    let normal_with_object = MemoryEnv {
        user_object: object(false),
        ..normal
    };
    assert_eq!(
        map(0x1001, &normal_with_object).unwrap().object,
        MappedObject::UserObject
    );
    assert_eq!(
        map(0x8061_5000, &normal).unwrap().object,
        MappedObject::NativeCallerBuffer
    );
    assert_eq!(
        map(0x8061_5001, &normal).unwrap().object,
        MappedObject::NativeAlloc { slot: 0 }
    );
    // Missing slot for a normal client is NotFound, not NotPrivileged: the
    // per-client lookup runs before the admin gate.
    let refused = deny(0x8061_5002, &normal);
    assert_eq!(refused.code, IoReturn::NotFound);
    assert_eq!(refused.rule, MemoryRule::AllocSlotMissing);
}

#[test]
fn native615_buffers_report_not_found() {
    let empty = MemoryEnv {
        native_caller_buffer: false,
        native_allocs: 0,
        ..admin_env()
    };
    let refused = deny(0x8061_5000, &empty);
    assert_eq!(refused.code, IoReturn::NotFound);
    assert_eq!(refused.rule, MemoryRule::CallerBufferMissing);
    let refused = deny(0x8061_5001, &empty);
    assert_eq!(refused.code, IoReturn::NotFound);
    assert_eq!(refused.rule, MemoryRule::AllocSlotMissing);

    let no_driver = MemoryEnv {
        driver_present: false,
        ..admin_env()
    };
    assert_eq!(deny(0x8061_5000, &no_driver).rule, MemoryRule::DriverAbsent);
}

#[test]
fn every_alloc_slot_round_trips() {
    let all = MemoryEnv {
        native_allocs: u64::MAX,
        ..admin_env()
    };
    for slot in 0..64u32 {
        let type_word = 0x8061_5001 + slot;
        let mapping = map(type_word, &all).unwrap();
        assert_eq!(mapping.object, MappedObject::NativeAlloc { slot });
    }
}

#[test]
fn shared_window_is_admin_only() {
    let mapping = map(1, &admin_env()).unwrap();
    assert_eq!(mapping.object, MappedObject::SharedWindow);
    assert!(mapping.options.anywhere);
    assert!(!mapping.options.write_combine);

    let no_window = MemoryEnv {
        shared_window: false,
        ..admin_env()
    };
    let refused = deny(1, &no_window);
    assert_eq!(refused.code, IoReturn::BadArgument);
    assert_eq!(refused.rule, MemoryRule::SharedWindowMissing);

    let normal = MemoryEnv {
        admin: false,
        ..admin_env()
    };
    let refused = deny(1, &normal);
    assert_eq!(refused.code, IoReturn::NotPrivileged);
    assert_eq!(refused.rule, MemoryRule::NotAdministrator);
}

#[test]
fn package_mapping_is_admin_only() {
    let mapping = map(0, &admin_env()).unwrap();
    assert_eq!(mapping.object, MappedObject::Package);
    assert!(!mapping.options.write_combine);

    let no_package = MemoryEnv {
        package_alloc_ok: false,
        ..admin_env()
    };
    let refused = deny(0, &no_package);
    assert_eq!(refused.code, IoReturn::BadArgument);
    assert_eq!(refused.rule, MemoryRule::PackageUnavailable);

    let normal = MemoryEnv {
        admin: false,
        package_alloc_ok: true,
        ..MemoryEnv::default()
    };
    assert_eq!(deny(0, &normal).code, IoReturn::NotPrivileged);
}

#[test]
fn unknown_types() {
    // Administrator: the type is simply not registered.
    let refused = deny(2, &admin_env());
    assert_eq!(refused.code, IoReturn::BadArgument);
    assert_eq!(refused.rule, MemoryRule::UnsupportedType);
    assert_eq!(
        deny(0x8061_5041, &admin_env()).rule,
        MemoryRule::UnsupportedType
    );
    assert_eq!(deny(0x2000, &admin_env()).rule, MemoryRule::UnsupportedType);

    // Normal client: the admin gate answers first.
    let normal = MemoryEnv {
        admin: false,
        ..MemoryEnv::default()
    };
    assert_eq!(deny(2, &normal).code, IoReturn::NotPrivileged);
    assert_eq!(deny(0x2000, &normal).rule, MemoryRule::NotAdministrator);
}

#[test]
fn max_mem_handle_is_65534() {
    assert_eq!(MAX_MEM_HANDLE, 65534);
}
