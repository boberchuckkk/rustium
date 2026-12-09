//! Deterministic fuzz harnesses for Rustium (Phase 8, ADR-0014).
//!
//! These are real randomized-input harnesses: a seeded xorshift PRNG
//! generates thousands of inputs per run and any panic aborts the run
//! with a failing exit code. They deliberately avoid `cargo-fuzz` /
//! libFuzzer because that requires a nightly toolchain, which the
//! project charter forbids changing. Running under LLVM sanitizers
//! with nightly remains a documented follow-up.
//!
//! Usage:
//!   cargo run -p rustium-fuzz -- parser <cases> <seed>
//!   cargo run -p rustium-fuzz -- network <cases> <seed>
//!   cargo run -p rustium-fuzz -- all <cases> <seed>

use std::time::{Instant, SystemTime};

use rustium_network::cache_lifetime;
use rustium_security::{CspPolicy, Origin};
use rustium_storage::Cookie;

/// Deterministic xorshift64* generator (no dependency, reproducible).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    #[allow(clippy::cast_possible_truncation)]
    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

const ALPHABET: &[u8] =
    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789<>\"'=/;:, &?#@!$%^()[]{}|\\";

#[allow(clippy::cast_possible_truncation)]
fn random_bytes(rng: &mut Rng, max_len: usize) -> Vec<u8> {
    let len = rng.below(max_len + 1);
    (0..len).map(|_| rng.next() as u8).collect()
}

fn random_string(rng: &mut Rng, max_len: usize) -> String {
    let len = rng.below(max_len + 1);
    (0..len)
        .map(|_| ALPHABET[rng.below(ALPHABET.len())] as char)
        .collect()
}

/// Parser harness: random bytes (including invalid UTF-8, which the
/// parser receives as lossy text) must not panic or hang.
fn fuzz_parser(cases: usize, seed: u64) {
    let mut rng = Rng::new(seed);
    let start = Instant::now();
    for _ in 0..cases {
        let bytes = random_bytes(&mut rng, 4096);
        let text = String::from_utf8_lossy(&bytes);
        let parsed = rustium_html::parse_document(&text).expect("parser must not panic");
        let _ = rustium_html::stylesheets_from_document(&parsed);
    }
    println!("parser: {cases} inputs, {:?}", start.elapsed());
}

/// Network-pipeline harness over the parsers owned by Rustium (URL,
/// CSP, cache-control, cookie). hyper's wire parser is third-party and
/// out of scope for this harness.
fn fuzz_network(cases: usize, seed: u64) {
    let mut rng = Rng::new(seed);
    let start = Instant::now();
    let now = SystemTime::now();
    for _ in 0..cases {
        let input = random_string(&mut rng, 512);
        let _ = Origin::parse(&input);
        let _ = CspPolicy::from_meta(&input);
        let _ = cache_lifetime(&[("cache-control".to_owned(), input.clone())]);
        let _ = Cookie::parse(&input, "http://localhost/", now);
    }
    println!("network: {cases} inputs, {:?}", start.elapsed());
}

/// CSS harness: random syntax must never panic in the parser or
/// selector parser. Semantic garbage is a normal parse failure.
fn fuzz_css(cases: usize, seed: u64) {
    let mut rng = Rng::new(seed);
    let start = Instant::now();
    for _ in 0..cases {
        let input = random_string(&mut rng, 512);
        let _ = rustium_css::parse(&input);
        let _ = rustium_css::parse_selector(&input);
        let _ = rustium_css::parse_color(&input);
        let _ = rustium_css::parse_length(&input);
    }
    println!("css: {cases} inputs, {:?}", start.elapsed());
}

fn usage() -> ! {
    eprintln!("usage: rustium-fuzz <parser|network|css|all> <cases> <seed>");
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let target = args.first().map_or("all", String::as_str);
    let cases = args.get(1).map_or(1_000, |value| {
        value.parse::<usize>().unwrap_or_else(|_| usage())
    });
    let seed = args
        .get(2)
        .map_or(1, |value| value.parse::<u64>().unwrap_or_else(|_| usage()));
    match target {
        "parser" => fuzz_parser(cases, seed),
        "network" => fuzz_network(cases, seed),
        "css" => fuzz_css(cases, seed),
        "all" => {
            fuzz_parser(cases, seed);
            fuzz_network(cases, seed);
            fuzz_css(cases, seed);
        }
        _ => usage(),
    }
}
