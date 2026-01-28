//! Read speed throttling for disk recovery
//!
//! Controls read speed to minimize stress on failing drives.
//! Features:
//! - Sector delay: pause after each sector read
//! - Chunk delay: pause after each chunk
//! - Speed limiting: enforce maximum MB/s
//! - Adaptive throttling: automatically slow down on errors

use std::time::{Duration, Instant};
use tracing::info;

use crate::config::TimingConfig;

/// Statistics about throttle behavior
#[derive(Debug, Clone, Default)]
pub struct ThrottleStats {
    /// Current speed multiplier (1.0 = normal, 2.0 = 2x slower)
    pub current_multiplier: f32,
    /// Total errors reported
    pub total_errors: u64,
    /// Total successes reported
    pub total_successes: u64,
    /// Number of times throttle was increased
    pub throttle_increases: u32,
    /// Number of times throttle was decreased
    pub throttle_decreases: u32,
}

/// Controls read speed to minimize stress on failing drives
pub struct ThrottleController {
    // Configuration
    sector_delay: Duration,
    chunk_delay: Duration,
    max_bytes_per_sec: u64, // 0 = unlimited
    adaptive: bool,

    // Adaptive throttling state
    current_multiplier: f32,
    consecutive_errors: u32,
    consecutive_success: u32,

    // Speed limiting state
    chunk_start_time: Option<Instant>,
    chunk_bytes_read: u64,

    // Statistics
    total_errors: u64,
    total_successes: u64,
    throttle_increases: u32,
    throttle_decreases: u32,
}

impl ThrottleController {
    /// Create a new throttle controller from timing configuration
    pub fn new(timing: &TimingConfig) -> Self {
        Self {
            sector_delay: Duration::from_micros(timing.sector_delay_us),
            chunk_delay: Duration::from_millis(timing.chunk_delay_ms),
            max_bytes_per_sec: timing.max_read_speed_mbps * 1024 * 1024, // Convert MB/s to bytes/s
            adaptive: timing.adaptive_throttle,
            current_multiplier: 1.0,
            consecutive_errors: 0,
            consecutive_success: 0,
            chunk_start_time: None,
            chunk_bytes_read: 0,
            total_errors: 0,
            total_successes: 0,
            throttle_increases: 0,
            throttle_decreases: 0,
        }
    }

    /// Check if any throttling is enabled
    pub fn is_enabled(&self) -> bool {
        self.sector_delay > Duration::ZERO
            || self.chunk_delay > Duration::ZERO
            || self.max_bytes_per_sec > 0
            || self.adaptive
    }

    /// Get the effective sector delay (with adaptive multiplier applied)
    pub fn effective_sector_delay(&self) -> Duration {
        if self.adaptive && self.current_multiplier > 1.0 {
            Duration::from_micros(
                (self.sector_delay.as_micros() as f32 * self.current_multiplier) as u64,
            )
        } else {
            self.sector_delay
        }
    }

    /// Call after each sector read to apply sector delay
    pub fn after_sector_read(&self) {
        let delay = self.effective_sector_delay();
        if delay > Duration::ZERO {
            std::thread::sleep(delay);
        }
    }

    /// Call before starting a new chunk to reset speed tracking
    pub fn before_chunk(&mut self) {
        self.chunk_start_time = Some(Instant::now());
        self.chunk_bytes_read = 0;
    }

    /// Call after completing a chunk
    ///
    /// Applies chunk delay and enforces speed limit if configured.
    pub fn after_chunk(&mut self, bytes_read: u64) {
        self.chunk_bytes_read = bytes_read;

        // Speed limit enforcement
        if self.max_bytes_per_sec > 0 {
            if let Some(start) = self.chunk_start_time {
                let elapsed = start.elapsed();
                let expected_duration =
                    Duration::from_secs_f64(bytes_read as f64 / self.max_bytes_per_sec as f64);

                if elapsed < expected_duration {
                    let sleep_duration = expected_duration - elapsed;
                    std::thread::sleep(sleep_duration);
                }
            }
        }

        // Chunk delay
        if self.chunk_delay > Duration::ZERO {
            std::thread::sleep(self.chunk_delay);
        }

        self.chunk_start_time = None;
    }

    /// Report a read error (for adaptive throttling)
    pub fn report_error(&mut self) {
        self.total_errors += 1;

        if !self.adaptive {
            return;
        }

        self.consecutive_success = 0;
        self.consecutive_errors += 1;

        // After 3 consecutive errors, increase the multiplier (max 10x)
        if self.consecutive_errors >= 3 {
            let old_multiplier = self.current_multiplier;
            self.current_multiplier = (self.current_multiplier * 1.5).min(10.0);
            self.consecutive_errors = 0;
            self.throttle_increases += 1;

            info!(
                "Adaptive throttle: slowing down {:.1}x -> {:.1}x (after errors)",
                old_multiplier, self.current_multiplier
            );
        }
    }

    /// Report a successful read (for adaptive throttling)
    pub fn report_success(&mut self) {
        self.total_successes += 1;

        if !self.adaptive {
            return;
        }

        self.consecutive_errors = 0;
        self.consecutive_success += 1;

        // After 20 consecutive successes, decrease the multiplier (min 1.0)
        if self.consecutive_success >= 20 && self.current_multiplier > 1.0 {
            let old_multiplier = self.current_multiplier;
            self.current_multiplier = (self.current_multiplier / 1.2).max(1.0);
            self.consecutive_success = 0;
            self.throttle_decreases += 1;

            info!(
                "Adaptive throttle: speeding up {:.1}x -> {:.1}x (after successes)",
                old_multiplier, self.current_multiplier
            );
        }
    }

    /// Get current throttle statistics
    pub fn stats(&self) -> ThrottleStats {
        ThrottleStats {
            current_multiplier: self.current_multiplier,
            total_errors: self.total_errors,
            total_successes: self.total_successes,
            throttle_increases: self.throttle_increases,
            throttle_decreases: self.throttle_decreases,
        }
    }

    /// Get the current adaptive multiplier
    pub fn current_multiplier(&self) -> f32 {
        self.current_multiplier
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_config(
        sector_delay_us: u64,
        chunk_delay_ms: u64,
        max_read_speed_mbps: u64,
        adaptive_throttle: bool,
    ) -> TimingConfig {
        TimingConfig {
            read_timeout_ms: 10000,
            batch_timeout_ms: 60000,
            retry_delay_ms: 100,
            device_settle_ms: 1000,
            sector_delay_us,
            chunk_delay_ms,
            max_read_speed_mbps,
            adaptive_throttle,
        }
    }

    #[test]
    fn test_new_disabled() {
        let config = make_config(0, 0, 0, false);
        let throttle = ThrottleController::new(&config);

        assert!(!throttle.is_enabled());
        assert_eq!(throttle.current_multiplier(), 1.0);
    }

    #[test]
    fn test_new_with_sector_delay() {
        let config = make_config(1000, 0, 0, false);
        let throttle = ThrottleController::new(&config);

        assert!(throttle.is_enabled());
        assert_eq!(throttle.effective_sector_delay(), Duration::from_micros(1000));
    }

    #[test]
    fn test_new_with_chunk_delay() {
        let config = make_config(0, 100, 0, false);
        let throttle = ThrottleController::new(&config);

        assert!(throttle.is_enabled());
    }

    #[test]
    fn test_new_with_speed_limit() {
        let config = make_config(0, 0, 50, false);
        let throttle = ThrottleController::new(&config);

        assert!(throttle.is_enabled());
    }

    #[test]
    fn test_adaptive_enabled() {
        let config = make_config(0, 0, 0, true);
        let throttle = ThrottleController::new(&config);

        assert!(throttle.is_enabled());
    }

    #[test]
    fn test_effective_sector_delay_no_adaptive() {
        let config = make_config(1000, 0, 0, false);
        let throttle = ThrottleController::new(&config);

        assert_eq!(throttle.effective_sector_delay(), Duration::from_micros(1000));
    }

    #[test]
    fn test_effective_sector_delay_with_adaptive_multiplier() {
        let config = make_config(1000, 0, 0, true);
        let mut throttle = ThrottleController::new(&config);

        // Initial state - no multiplier effect
        assert_eq!(throttle.effective_sector_delay(), Duration::from_micros(1000));

        // Trigger adaptive increase (3 errors)
        throttle.report_error();
        throttle.report_error();
        throttle.report_error();

        // Multiplier should be 1.5x now
        assert!(throttle.current_multiplier() > 1.0);
        let expected = Duration::from_micros((1000.0 * throttle.current_multiplier()) as u64);
        assert_eq!(throttle.effective_sector_delay(), expected);
    }

    #[test]
    fn test_adaptive_throttle_increases_on_errors() {
        let config = make_config(1000, 0, 0, true);
        let mut throttle = ThrottleController::new(&config);

        assert_eq!(throttle.current_multiplier(), 1.0);

        // 3 consecutive errors trigger increase
        throttle.report_error();
        throttle.report_error();
        assert_eq!(throttle.current_multiplier(), 1.0); // Not yet

        throttle.report_error();
        assert!((throttle.current_multiplier() - 1.5).abs() < 0.01);

        // 3 more errors
        throttle.report_error();
        throttle.report_error();
        throttle.report_error();
        assert!((throttle.current_multiplier() - 2.25).abs() < 0.01);
    }

    #[test]
    fn test_adaptive_throttle_decreases_on_success() {
        let config = make_config(1000, 0, 0, true);
        let mut throttle = ThrottleController::new(&config);

        // First increase the multiplier
        for _ in 0..9 {
            throttle.report_error();
        }
        let high_multiplier = throttle.current_multiplier();
        assert!(high_multiplier > 2.0);

        // Now 20 successes should decrease it
        for _ in 0..20 {
            throttle.report_success();
        }
        assert!(throttle.current_multiplier() < high_multiplier);
    }

    #[test]
    fn test_adaptive_throttle_max_multiplier() {
        let config = make_config(1000, 0, 0, true);
        let mut throttle = ThrottleController::new(&config);

        // Many errors should cap at 10x
        for _ in 0..100 {
            throttle.report_error();
        }
        assert!(throttle.current_multiplier() <= 10.0);
    }

    #[test]
    fn test_adaptive_throttle_min_multiplier() {
        let config = make_config(1000, 0, 0, true);
        let mut throttle = ThrottleController::new(&config);

        // Increase first
        for _ in 0..6 {
            throttle.report_error();
        }

        // Many successes should not go below 1.0
        for _ in 0..1000 {
            throttle.report_success();
        }
        assert!(throttle.current_multiplier() >= 1.0);
    }

    #[test]
    fn test_adaptive_resets_consecutive_on_opposite() {
        let config = make_config(1000, 0, 0, true);
        let mut throttle = ThrottleController::new(&config);

        // 2 errors, then success resets
        throttle.report_error();
        throttle.report_error();
        throttle.report_success();

        // 2 more errors shouldn't trigger increase (need 3 consecutive)
        throttle.report_error();
        throttle.report_error();
        assert_eq!(throttle.current_multiplier(), 1.0);
    }

    #[test]
    fn test_stats() {
        let config = make_config(1000, 0, 0, true);
        let mut throttle = ThrottleController::new(&config);

        throttle.report_error();
        throttle.report_error();
        throttle.report_error(); // triggers increase
        throttle.report_success();
        throttle.report_success();

        let stats = throttle.stats();
        assert_eq!(stats.total_errors, 3);
        assert_eq!(stats.total_successes, 2);
        assert_eq!(stats.throttle_increases, 1);
        assert_eq!(stats.throttle_decreases, 0);
        assert!(stats.current_multiplier > 1.0);
    }

    #[test]
    fn test_non_adaptive_ignores_error_success() {
        let config = make_config(1000, 0, 0, false);
        let mut throttle = ThrottleController::new(&config);

        // Many errors shouldn't change multiplier
        for _ in 0..100 {
            throttle.report_error();
        }
        assert_eq!(throttle.current_multiplier(), 1.0);

        // Stats should still be tracked
        let stats = throttle.stats();
        assert_eq!(stats.total_errors, 100);
    }

    // ========== Timing Tests ==========

    #[test]
    fn test_sector_delay_timing() {
        let config = make_config(10_000, 0, 0, false); // 10ms delay
        let throttle = ThrottleController::new(&config);

        let start = Instant::now();
        throttle.after_sector_read();
        let elapsed = start.elapsed();

        // Should have waited at least 10ms (with some tolerance)
        assert!(elapsed >= Duration::from_millis(9), "Expected ~10ms delay, got {:?}", elapsed);
        assert!(elapsed < Duration::from_millis(50), "Delay too long: {:?}", elapsed);
    }

    #[test]
    fn test_chunk_delay_timing() {
        let config = make_config(0, 20, 0, false); // 20ms chunk delay
        let mut throttle = ThrottleController::new(&config);

        throttle.before_chunk();
        let start = Instant::now();
        throttle.after_chunk(1024);
        let elapsed = start.elapsed();

        // Should have waited at least 20ms
        assert!(elapsed >= Duration::from_millis(19), "Expected ~20ms delay, got {:?}", elapsed);
        assert!(elapsed < Duration::from_millis(100), "Delay too long: {:?}", elapsed);
    }

    #[test]
    fn test_no_delay_when_disabled() {
        let config = make_config(0, 0, 0, false);
        let mut throttle = ThrottleController::new(&config);

        let start = Instant::now();
        throttle.after_sector_read();
        throttle.before_chunk();
        throttle.after_chunk(1024);
        let elapsed = start.elapsed();

        // Should be nearly instant (< 1ms)
        assert!(elapsed < Duration::from_millis(1), "Should be instant, got {:?}", elapsed);
    }

    // ========== Speed Limiting Tests ==========

    #[test]
    fn test_speed_limit_slows_down() {
        // 1 MB/s limit, read 100KB -> should take ~100ms
        let config = make_config(0, 0, 1, false);
        let mut throttle = ThrottleController::new(&config);

        throttle.before_chunk();

        // Simulate instant read of 100KB
        let start = Instant::now();
        throttle.after_chunk(100 * 1024); // 100KB
        let elapsed = start.elapsed();

        // At 1 MB/s, 100KB should take ~100ms
        assert!(elapsed >= Duration::from_millis(90), "Expected ~100ms, got {:?}", elapsed);
        assert!(elapsed < Duration::from_millis(200), "Delay too long: {:?}", elapsed);
    }

    #[test]
    fn test_speed_limit_no_delay_if_slow_enough() {
        // 100 MB/s limit
        let config = make_config(0, 0, 100, false);
        let mut throttle = ThrottleController::new(&config);

        throttle.before_chunk();

        // Simulate slow read (sleep 50ms then call after_chunk)
        std::thread::sleep(Duration::from_millis(50));

        let start = Instant::now();
        throttle.after_chunk(1024); // Only 1KB, way under limit
        let elapsed = start.elapsed();

        // Should not add extra delay
        assert!(elapsed < Duration::from_millis(5), "Should be instant, got {:?}", elapsed);
    }

    #[test]
    fn test_speed_limit_combined_with_chunk_delay() {
        // 10 MB/s limit + 10ms chunk delay
        let config = make_config(0, 10, 10, false);
        let mut throttle = ThrottleController::new(&config);

        throttle.before_chunk();

        let start = Instant::now();
        throttle.after_chunk(100 * 1024); // 100KB at 10MB/s = 10ms speed limit
        let elapsed = start.elapsed();

        // Should have both speed limit (~10ms) and chunk delay (10ms) = ~20ms total
        assert!(elapsed >= Duration::from_millis(18), "Expected ~20ms, got {:?}", elapsed);
    }

    // ========== Chunk Workflow Tests ==========

    #[test]
    fn test_before_chunk_resets_timing() {
        let config = make_config(0, 0, 1, false); // 1 MB/s
        let mut throttle = ThrottleController::new(&config);

        // First chunk
        throttle.before_chunk();
        std::thread::sleep(Duration::from_millis(10));
        throttle.after_chunk(10 * 1024); // 10KB

        // Second chunk - timing should reset
        throttle.before_chunk();
        let start = Instant::now();
        throttle.after_chunk(100 * 1024); // 100KB -> should wait ~100ms
        let elapsed = start.elapsed();

        assert!(elapsed >= Duration::from_millis(90), "Timing not reset, got {:?}", elapsed);
    }

    #[test]
    fn test_multiple_chunks_independent() {
        let config = make_config(0, 5, 0, false); // 5ms chunk delay
        let mut throttle = ThrottleController::new(&config);

        let start = Instant::now();

        for _ in 0..3 {
            throttle.before_chunk();
            throttle.after_chunk(1024);
        }

        let elapsed = start.elapsed();

        // 3 chunks * 5ms = 15ms minimum
        assert!(elapsed >= Duration::from_millis(14), "Expected ~15ms, got {:?}", elapsed);
    }

    // ========== Adaptive Throttle Edge Cases ==========

    #[test]
    fn test_adaptive_with_sector_delay_interaction() {
        let config = make_config(1000, 0, 0, true); // 1ms base delay, adaptive
        let mut throttle = ThrottleController::new(&config);

        // Base delay
        assert_eq!(throttle.effective_sector_delay(), Duration::from_micros(1000));

        // Trigger 2 increases (6 errors)
        for _ in 0..6 {
            throttle.report_error();
        }

        // Should be 1000 * 1.5 * 1.5 = 2250us
        let delay = throttle.effective_sector_delay();
        assert!(delay >= Duration::from_micros(2200), "Expected ~2250us, got {:?}", delay);
        assert!(delay <= Duration::from_micros(2300), "Expected ~2250us, got {:?}", delay);
    }

    #[test]
    fn test_adaptive_recovery_full_cycle() {
        let config = make_config(1000, 0, 0, true);
        let mut throttle = ThrottleController::new(&config);

        // Increase to max (10x)
        for _ in 0..100 {
            throttle.report_error();
        }
        assert!((throttle.current_multiplier() - 10.0).abs() < 0.1);

        // Recover back to 1.0
        for _ in 0..500 {
            throttle.report_success();
        }
        assert!((throttle.current_multiplier() - 1.0).abs() < 0.1);

        let stats = throttle.stats();
        assert!(stats.throttle_increases > 0);
        assert!(stats.throttle_decreases > 0);
    }

    #[test]
    fn test_mixed_errors_and_successes() {
        let config = make_config(1000, 0, 0, true);
        let mut throttle = ThrottleController::new(&config);

        // Pattern: 2 errors, 1 success, 2 errors, 1 success...
        // Should never trigger increase (needs 3 consecutive)
        for _ in 0..50 {
            throttle.report_error();
            throttle.report_error();
            throttle.report_success();
        }

        assert_eq!(throttle.current_multiplier(), 1.0);
        let stats = throttle.stats();
        assert_eq!(stats.total_errors, 100);
        assert_eq!(stats.total_successes, 50);
        assert_eq!(stats.throttle_increases, 0);
    }

    #[test]
    fn test_stats_after_many_operations() {
        let config = make_config(0, 0, 0, true);
        let mut throttle = ThrottleController::new(&config);

        // Simulate realistic pattern: mostly success with occasional errors
        // i % 50 == 0 happens at 0, 50, 100, ..., 950 = 20 times
        for i in 0..1000 {
            if i % 50 == 0 {
                // Burst of 3 errors every 50 operations
                throttle.report_error();
                throttle.report_error();
                throttle.report_error();
            } else {
                throttle.report_success();
            }
        }

        let stats = throttle.stats();
        assert_eq!(stats.total_errors, 60); // 20 bursts * 3 errors
        assert_eq!(stats.total_successes, 980); // 1000 - 20 = 980 successes
        assert!(stats.throttle_increases > 0);
    }

    // ========== Config Conversion Tests ==========

    #[test]
    fn test_speed_limit_conversion() {
        // 50 MB/s should convert to 50*1024*1024 bytes/sec
        let config = make_config(0, 0, 50, false);
        let throttle = ThrottleController::new(&config);

        // Internal max_bytes_per_sec should be 50 MB
        assert!(throttle.is_enabled());
    }

    #[test]
    fn test_all_options_enabled() {
        let config = make_config(500, 10, 100, true);
        let mut throttle = ThrottleController::new(&config);

        assert!(throttle.is_enabled());

        // All features should work together
        throttle.before_chunk();
        throttle.report_success();
        throttle.after_sector_read();
        throttle.after_chunk(1024);

        let stats = throttle.stats();
        assert_eq!(stats.total_successes, 1);
    }

    #[test]
    fn test_zero_bytes_chunk() {
        let config = make_config(0, 10, 50, false);
        let mut throttle = ThrottleController::new(&config);

        throttle.before_chunk();
        // Should not panic with 0 bytes
        throttle.after_chunk(0);
    }

    #[test]
    fn test_large_bytes_chunk() {
        let config = make_config(0, 0, 1000, false); // 1000 MB/s (very high)
        let mut throttle = ThrottleController::new(&config);

        throttle.before_chunk();
        // Should handle large values without overflow
        throttle.after_chunk(10 * 1024 * 1024 * 1024); // 10 GB
    }
}
