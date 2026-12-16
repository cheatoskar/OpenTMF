cpal 0.16.0 from crates.io (Apache-2.0, see LICENSE), unchanged except `src/host/aaudio/mod.rs`:
output streams request `AudioPerformanceMode::LowLatency` and keep the buffer at two bursts. Examples and benches removed.
Drop this copy once an upstream cpal release sets the performance mode.
