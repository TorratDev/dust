//! Shared benchmark types, FNV-1a hashing, percentile math, RSS lookup, and output formatting.

const FNV1A_OFFSET_BASIS: u64 = 0xCBF2_9CE4_8422_2325;
const FNV1A_PRIME: u64 = 0x0000_0100_0000_01B3;

#[derive(Clone, Debug)]
pub struct BenchResult {
    pub console: &'static str,
    pub name: &'static str,
    pub unit: &'static str,
    pub ns: u64,
    pub ops: u64,
    pub p50_ns: u64,
    pub p99_ns: u64,
    pub checksum: u64,
}

#[inline]
pub fn fnv1a_init() -> u64 {
    FNV1A_OFFSET_BASIS
}

#[inline]
pub fn fnv1a_u64(hash: u64, val: u64) -> u64 {
    fnv1a_bytes(hash, &val.to_le_bytes())
}

#[inline]
pub fn fnv1a_u32(hash: u64, val: u32) -> u64 {
    fnv1a_bytes(hash, &val.to_le_bytes())
}

#[inline]
pub fn fnv1a_u16(hash: u64, val: u16) -> u64 {
    fnv1a_bytes(hash, &val.to_le_bytes())
}

#[inline]
pub fn fnv1a_bytes(mut hash: u64, data: &[u8]) -> u64 {
    for &b in data {
        hash = (hash ^ u64::from(b)).wrapping_mul(FNV1A_PRIME);
    }
    hash
}

#[inline]
pub fn fnv1a_str(hash: u64, s: &str) -> u64 {
    fnv1a_bytes(hash, s.as_bytes())
}

pub fn percentiles_ns(samples: &mut [u64]) -> (u64, u64) {
    let n = samples.len();
    if n == 0 {
        return (0, 0);
    }
    samples.sort_unstable();
    let p50_idx = (n - 1) / 2;
    let p99_idx = ((n - 1) * 99) / 100;
    (samples[p50_idx], samples[p99_idx])
}

pub fn max_rss_kb() -> u64 {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            if let Some(num) = rest.split_whitespace().next() {
                if let Ok(kb) = num.parse::<u64>() {
                    return kb;
                }
            }
        }
    }
    0
}

pub fn print_bench_with_tier(r: &BenchResult, tier: &str) {
    let rss_kb = max_rss_kb();
    println!(
        "BENCH console={} tier={} name={} ns={} ops={} unit={} p50_ns={} p99_ns={} rss_kb={} checksum={}",
        r.console, tier, r.name, r.ns, r.ops, r.unit, r.p50_ns, r.p99_ns, rss_kb, r.checksum
    );
}

pub fn print_bench(r: &BenchResult) {
    let tier = if r.name.ends_with("_ref") || r.name.ends_with("_avx2") {
        "ref"
    } else {
        "micro"
    };
    print_bench_with_tier(r, tier);
}
