//! Decodes the "GPU Engine" counter block: one running time per process and engine.

use crate::calc::percent;

pub type Luid = [u32; 2];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Engine {
    pub luid: Luid,
    pub engine: u32,
    pub process: u32,
    /// In 100 ns units.
    pub running: u64,
}

#[derive(Debug, Default, PartialEq)]
pub struct Reading {
    /// In 100 ns units.
    pub clock: u64,
    /// Sorted, so two readings can be matched up.
    pub engines: Vec<Engine>,
}

/// Reads PERF_DATA_HEADER, PERF_COUNTER_HEADER and PERF_MULTI_INSTANCES for one counter.
pub fn decode(block: &[u8]) -> Option<Reading> {
    const HEADER: usize = 48;
    const MULTIPLE_INSTANCES: u32 = 4;
    let (status, kind) = (u32_at(block, HEADER)?, u32_at(block, HEADER + 4)?);
    if status != 0 || kind != MULTIPLE_INSTANCES {
        return None;
    }
    let count = u32_at(block, HEADER + 20)?;
    let mut engines = Vec::new();
    let mut at = HEADER + 24;
    for _ in 0..count {
        let value_at = at.checked_add(u32_at(block, at)? as usize)?;
        let running = u64_at(block, value_at.checked_add(8)?)?;
        if let Some((process, luid, engine)) = parse_name(block.get(at + 8..value_at)?) {
            engines.push(Engine { luid, engine, process, running });
        }
        at = value_at.checked_add(u32_at(block, value_at + 4)? as usize)?;
    }
    engines.sort_unstable();
    Some(Reading { clock: u64_at(block, 16)?, engines })
}

fn u32_at(block: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(block.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(block: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(block.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// Splits `pid_4_luid_0x00000000_0x0000FE47_phys_0_eng_0_engtype_3D`.
fn parse_name(utf16: &[u8]) -> Option<(u32, Luid, u32)> {
    let mut text = [0u8; 64];
    for (to, from) in text.iter_mut().zip(utf16.chunks_exact(2)) {
        *to = if from[1] == 0 { from[0] } else { b'?' };
    }
    let mut parts = std::str::from_utf8(&text).ok()?.split('_');
    let mut after = |label: &str| if parts.next()? == label { parts.next() } else { None };
    let process = after("pid")?.parse().ok()?;
    let high = hex(after("luid")?)?;
    let low = hex(parts.next()?)?;
    let mut after = |label: &str| if parts.next()? == label { parts.next() } else { None };
    after("phys")?;
    let engine = after("eng")?.parse().ok()?;
    Some((process, [low, high], engine))
}

fn hex(text: &str) -> Option<u32> {
    u32::from_str_radix(text.strip_prefix("0x")?, 16).ok()
}

/// Like Task Manager: the busiest engine is the GPU's load.
pub fn load(before: &Reading, now: &Reading, luid: Luid) -> f32 {
    if before.engines.is_empty() {
        return 0.0;
    }
    let same_engine = |a: &Engine, b: &Engine| a.engine == b.engine;
    let mine = now.engines.iter().filter(|e| e.luid == luid).copied().collect::<Vec<_>>();
    let busiest = mine.chunk_by(same_engine).map(|users| users.iter().map(|e| ran_since(before, e)).sum()).max();
    percent(busiest.unwrap_or(0), now.clock.saturating_sub(before.clock))
}

fn ran_since(before: &Reading, now: &Engine) -> u64 {
    let key = |e: &Engine| (e.luid, e.engine, e.process);
    let earlier = before.engines.binary_search_by_key(&key(now), key).map_or(0, |i| before.engines[i].running);
    now.running.saturating_sub(earlier)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Luid = [0xFE47, 0];
    const B: Luid = [0x43DD29, 0];

    fn block(clock: u64, instances: &[(&str, u64)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (name, value) in instances {
            let mut text: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            text.resize(text.len().next_multiple_of(8), 0);
            body.extend_from_slice(&(text.len() as u32 + 8).to_le_bytes());
            body.extend_from_slice(&7u32.to_le_bytes());
            body.extend_from_slice(&text);
            body.extend_from_slice(&8u32.to_le_bytes());
            body.extend_from_slice(&16u32.to_le_bytes());
            body.extend_from_slice(&value.to_le_bytes());
        }
        let mut out = vec![0; 48];
        out[4] = 1;
        out[16..24].copy_from_slice(&clock.to_le_bytes());
        for word in [0, 4, body.len() as u32 + 24, 0, body.len() as u32 + 8, instances.len() as u32] {
            out.extend_from_slice(&u32::to_le_bytes(word));
        }
        out.extend_from_slice(&body);
        let total = out.len() as u32;
        out[..4].copy_from_slice(&total.to_le_bytes());
        out
    }

    fn engine(luid: Luid, engine: u32, process: u32, running: u64) -> Engine {
        Engine { luid, engine, process, running }
    }

    #[test]
    fn block_is_decoded_and_sorted() {
        let bytes = block(
            99,
            &[
                ("pid_15036_luid_0x00000000_0x0043DD29_phys_0_eng_9_engtype_Video Codec 0", 5),
                ("pid_4_luid_0x00000000_0x0000FE47_phys_0_eng_0_engtype_3D", 6),
                ("something else", 7),
            ],
        );
        let expected = Reading { clock: 99, engines: vec![engine(A, 0, 4, 6), engine(B, 9, 15036, 5)] };
        assert_eq!(decode(&bytes), Some(expected));
    }

    #[test]
    fn error_blocks_are_refused() {
        let mut bytes = block(1, &[]);
        bytes[48] = 5;
        assert_eq!(decode(&bytes), None);
        assert_eq!(decode(&[]), None);
    }

    #[test]
    fn damaged_blocks_never_panic() {
        let good = block(9, &[("pid_1_luid_0x00000000_0x0000FE47_phys_0_eng_0_engtype_3D", 5); 4]);
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..100_000 {
            let mut bad = good.clone();
            for _ in 0..3 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let at = (seed >> 8) as usize % bad.len();
                bad[at] = seed as u8;
            }
            bad.truncate((seed >> 32) as usize % (good.len() + 1));
            if let Some(reading) = decode(&bad) {
                assert!(reading.engines.len() <= 4);
            }
        }
    }

    #[test]
    fn load_adds_processes_per_engine_and_takes_the_busiest_engine() {
        let before = Reading { clock: 0, engines: vec![engine(A, 0, 1, 10), engine(A, 0, 2, 0), engine(A, 1, 1, 0)] };
        let now = Reading {
            clock: 100,
            engines: vec![engine(A, 0, 1, 40), engine(A, 0, 2, 20), engine(A, 1, 1, 30), engine(B, 0, 1, 99)],
        };
        assert_eq!(load(&before, &now, A), 50.0);
    }

    #[test]
    fn processes_that_start_or_stop_do_not_distort_the_load() {
        let before = Reading { clock: 0, engines: vec![engine(A, 0, 1, 1_000), engine(A, 0, 2, 5)] };
        let now = Reading { clock: 100, engines: vec![engine(A, 0, 2, 15), engine(A, 0, 3, 20)] };
        assert_eq!(load(&before, &now, A), 30.0);
    }

    #[test]
    fn load_is_zero_without_an_earlier_reading() {
        let now = Reading { clock: 100, engines: vec![engine(A, 0, 1, 90)] };
        assert_eq!(load(&Reading::default(), &now, A), 0.0);
    }
}
