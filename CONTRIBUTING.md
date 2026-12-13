# Contributing

Use the pinned Rust toolchain and public enzUI revisions. Verify observable behavior with focused tests. Use disposable XDG paths for local checks and leave real user data untouched.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked
cargo build --locked
```

Contributions use the MIT license. Preserve third-party notices.
