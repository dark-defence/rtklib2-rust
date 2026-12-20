use proptest::strategy::Strategy;
use proptest::test_runner::{Config, RngAlgorithm, RngSeed, TestCaseResult, TestRunner};

pub fn check<S: Strategy>(
    cases: u32,
    seed: u64,
    strategy: S,
    law: impl Fn(S::Value) -> TestCaseResult,
) {
    let config = Config {
        cases,
        rng_seed: RngSeed::Fixed(seed),
        rng_algorithm: RngAlgorithm::ChaCha,
        failure_persistence: None,
        max_local_rejects: 0,
        max_global_rejects: 0,
        max_flat_map_regens: 0,
        max_shrink_iters: 256,
        ..Config::default()
    };
    TestRunner::new(config).run(&strategy, law).unwrap();
}
