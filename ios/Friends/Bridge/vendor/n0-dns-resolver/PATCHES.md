n0-dns-resolver 0.1.2 from crates.io (https://github.com/n0-computer/iroh, MIT OR Apache-2.0), without its tests, examples and CI files.

Changed for SZ Chat: on iOS the system's nameservers come from the public `<resolv.h>` (`src/system_config/ios.rs` and `ios.c`, built by `build.rs`) instead of SystemConfiguration's dynamic store, which is not public there. `Cargo.toml` and `src/system_config.rs` select it. Other platforms are unchanged. Remove this copy once upstream does the same.
