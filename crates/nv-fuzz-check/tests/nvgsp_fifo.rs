//! Target: `nvgsp-fifo` — GPFIFO ring state, host/segment planning, fence-tail
//! and GPFIFO entry encoding, and the stamp-region validators.
//!
//! Every case drives the public state machine with attacker-controlled
//! capacities, offsets, VAs, sequences, dword counts and segment arrays. Valid
//! and invalid states are mixed so both the accept and reject paths run.

use nv_fuzz_check as fz;
use nvgsp_fifo::exec::{EXEC_NO_PREFETCH, GpEntry, Segment, entry_high, entry_low};
use nvgsp_fifo::ring::{Gpfifo, PB_SLOT_BYTES, Ring, RingRole, slot_align};
use nvgsp_fifo::stamp::{STAMP_MAX_CLIENT_SLOTS, stamp_offset, stamp_va_in_region};
use nvgsp_fifo::tail::{GpuStamp, SemRelease, segment_tail};

fn ring_from_identity(bytes: &[u8]) -> Result<Ring, nvgsp_fifo::ring::RingError> {
    let role = match bytes.first().copied().unwrap_or(0) % 3 {
        0 => RingRole::SharedGr,
        1 => RingRole::SharedCe,
        _ => RingRole::Client {
            slot: (bytes.get(1).copied().unwrap_or(0) as u16) % (STAMP_MAX_CLIENT_SLOTS + 1),
        },
    };
    let capacity = match bytes.get(2).copied().unwrap_or(0) % 8 {
        0 => 0,
        1 => 255,
        2 => 256,
        3 => 512,
        4 => 4096,
        5 => PB_SLOT_BYTES,
        6 => 0xffff_0000,
        _ => 0x0004_0000,
    };
    let load_u64 = |at: usize| -> u64 {
        let mut word = [0u8; 8];
        for (index, slot) in word.iter_mut().enumerate() {
            *slot = bytes.get(at + index).copied().unwrap_or(0);
        }
        u64::from_le_bytes(word) & ((1 << 40) - 1)
    };
    Ring::new(role, capacity, load_u64(3), load_u64(11))
}

fn base_identity() -> [u8; 19] {
    let mut bytes = [0u8; 19];
    bytes[0] = 0; // RingRole::SharedGr
    bytes[2] = 4; // capacity 4096
    bytes[3..11].copy_from_slice(&0x1_0400_0000u64.to_le_bytes());
    bytes[11..19].copy_from_slice(&0x1069_0000u64.to_le_bytes());
    bytes
}

fn random_segment(rng: &mut fz::Rng, valid_bias: bool) -> Segment {
    if valid_bias {
        let va = match rng.below(3) {
            0 => (rng.below(1 << 20) as u64) * 4,
            1 => (rng.below(1 << 24) as u64) * 4,
            _ => (rng.next_u64() % (1u64 << 40)) & !3,
        };
        let dwords = 1 + rng.below(0x40) as u32;
        let flags = if rng.next_bool() { 0 } else { EXEC_NO_PREFETCH };
        Segment::new(va, dwords, flags)
    } else {
        Segment::new(
            match rng.below(3) {
                0 => rng.next_u64(),
                1 => (1u64 << 40) + rng.below(16) as u64,
                _ => rng.next_u64() & !3,
            },
            match rng.below(4) {
                0 => 0,
                1 => 1 << 21,
                2 => u32::MAX,
                _ => rng.next_u32(),
            },
            rng.next_u32(),
        )
    }
}

fn hammer_ring(rng: &mut fz::Rng, identity: &[u8]) {
    if let Ok(mut ring) = ring_from_identity(identity) {
        // Host submissions: plan, build, commit in the same order the driver
        // uses, with attacker-controlled dword counts and signals.
        for _ in 0..3 {
            let count = match rng.below(5) {
                0 => 0,
                1 => 1,
                2 => rng.below(64) as u32,
                3 => u32::MAX,
                _ => ring.pb_bytes / 4,
            };
            let plan = ring.plan_host_submit(count);
            let seq = ring.begin_host_submit();
            let batch = ring.build_host_batch(count, seq);
            let _ = batch.tail;
            let _ = batch.tail_va;
            let _ = batch.slot_bytes;
            let _ = batch.entry.encode();
            let _ = GpEntry::decode(batch.entry.encode());
            if let Ok(plan) = plan {
                ring.finish_host_plan(&plan);
                let bytes = plan.bytes;
                let _ = ring.commit_host_submit(bytes, rng.next_bool());
            }
            let _ = ring.fence_reached(rng.next_u32());
        }

        // Segment submissions: 0..=65 entries, mix of valid and hostile.
        for _ in 0..3 {
            let count = rng.below(66);
            let valid_bias = rng.next_bool();
            let segments: Vec<Segment> = (0..count)
                .map(|_| random_segment(rng, valid_bias))
                .collect();
            let plan = ring.plan_segments(count as u32);
            let seq = ring.begin_segment_submit();
            let stamp = if rng.next_bool() {
                Some(GpuStamp::new(rng.next_u64(), rng.next_u32()))
            } else {
                None
            };
            let coherent = rng.next_bool();
            let no_wfi = rng.next_bool();
            if let Ok(batch) = ring.build_segment_batch(&segments, coherent, stamp, seq, no_wfi) {
                let _ = batch.tail_words.len();
                for entry in &batch.entries {
                    let _ = entry.encode();
                }
            }
            if let Ok(plan) = plan {
                ring.finish_segment_plan(&plan);
                let _ = ring.commit_segments(
                    if rng.next_bool() {
                        count as u32
                    } else {
                        rng.below(128) as u32
                    },
                    coherent,
                );
            }
        }

        // GPFIFO ring itself.
        for _ in 0..4 {
            let entry = GpEntry::new(rng.next_u64(), rng.next_u32(), rng.next_u32());
            let words = entry.encode();
            let _ = entry.sync_wait();
            let _ = GpEntry::decode(words);
            ring.gpfifo.push(entry);
            ring.gpfifo.set_get(rng.next_u32());
            let _ = ring.gpfifo.entry_before_get(rng.next_u32());
            let _ = ring.gpfifo.capture_before_get();
            let _ = ring.gpfifo.entries().len();
            let _ = ring.gpfifo.put();
            let _ = ring.gpfifo.get();
        }
    }

    // Pure helpers, independent of a valid ring.
    let a = rng.next_u32();
    let b = rng.next_u32();
    let c = rng.next_u32();
    let d = rng.next_u64();
    let _ = slot_align(a);
    let _ = slot_align(b);
    let _ = entry_low(d);
    let _ = entry_high(d, b, c);
    let _ = Segment::new(d, b, c).validate();
    let _ = segment_tail(
        rng.next_bool(),
        if rng.next_bool() {
            Some(GpuStamp::new(d, c))
        } else {
            None
        },
        SemRelease {
            sem_va: d,
            seq: b,
            no_wfi: rng.next_bool(),
        },
    );
    let _ = SemRelease::wfi(d, b).words();
    let _ = SemRelease::no_wfi(d, b).words();
    let _ = GpuStamp::new(d, c).words();
    let _ = stamp_offset(d);
    let _ = stamp_va_in_region(d);
    let mut gpfifo = Gpfifo::new();
    gpfifo.push(GpEntry::new(d, b, c));
    gpfifo.set_get(a);
    let _ = gpfifo.capture_before_get();
}

#[test]
fn fuzz_nvgsp_fifo() {
    let mut run = fz::TargetRun::new("nvgsp_fifo");
    let config = fz::Config::from_env();

    // Exhaustive sweeps over the entry geometry that matters most.
    for dwords in [
        0u32,
        1,
        2,
        0x1f,
        0x20,
        1 << 20,
        (1 << 21) - 1,
        1 << 21,
        u32::MAX,
    ] {
        for flags in [0u32, EXEC_NO_PREFETCH, u32::MAX] {
            let entry = GpEntry::new(0x1069_0000, dwords, flags);
            let input = entry.encode();
            let mut bytes = Vec::with_capacity(8);
            for word in input {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
            let note = format!("dwords={dwords} flags={flags:#x}");
            run.check("bitflip", None, &bytes, &note, || {
                let decoded = GpEntry::decode([input[0], input[1]]);
                let _ = decoded.encode();
                let _ = decoded.sync_wait();
                let _ = entry_high(0x1069_0000, dwords, flags);
                let _ = entry_low(0x1069_0000);
            });
        }
    }
    for capacity in [0u32, 1, 255, 256, 512, 4096, !255] {
        for role in [
            RingRole::SharedGr,
            RingRole::SharedCe,
            RingRole::Client { slot: 0 },
            RingRole::Client { slot: u16::MAX },
        ] {
            let note = format!("capacity={capacity} role={role:?}");
            run.check("oversized", None, &capacity.to_le_bytes(), &note, || {
                if let Ok(ring) = Ring::new(role, capacity, 0x1_0400_0000, 0x1069_0000) {
                    let _ = ring.plan_host_submit(0);
                    let _ = ring.plan_host_submit(u32::MAX);
                    let _ = ring.plan_segments(0);
                    let _ = ring.plan_segments(1);
                    let _ = ring.plan_segments(64);
                    let _ = ring.plan_segments(65);
                    let _ = ring.build_host_batch(u32::MAX, u32::MAX);
                }
            });
        }
    }

    // Parameter-block corpus: every prefix, every single-bit flip and random
    // mutations of a valid ring identity.
    let base = base_identity();
    let mut sweep_rng = fz::case_rng(config.seed ^ 0x5249_4e47, 0);
    for cut in 0..=base.len() {
        let input = &base[..cut];
        run.check("truncate", None, input, "ring identity prefix", || {
            hammer_ring(&mut sweep_rng, input);
        });
    }
    for bit in 0..base.len() * 8 {
        let input = fz::bit_flip(&base, bit);
        run.check("bitflip", None, &input, "ring identity bit", || {
            hammer_ring(&mut sweep_rng, &input);
        });
    }

    for iteration in config.iterations() {
        let mut rng = fz::case_rng(config.seed, iteration);
        let (strategy, input) = if iteration % 3 == 0 {
            ("mutate", fz::mutate(&mut rng, &base))
        } else {
            let mut bytes = [0u8; 32];
            rng.fill(&mut bytes);
            ("random", bytes.to_vec())
        };
        run.check(
            strategy,
            Some(iteration),
            &input,
            "ring identity state machine",
            || {
                hammer_ring(&mut rng, &input);
            },
        );
    }

    run.finish();
}
