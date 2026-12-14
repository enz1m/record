# Offline Cargo sources

Regenerate the vendor archive whenever `Cargo.lock` changes, using the pinned toolchain and a populated Cargo cache. Keep the staging directory outside the source checkout.

```sh
cargo vendor --locked --versioned-dirs "$stage/vendor" > "$stage/vendor-config.toml"
sed "s|$stage/vendor|vendor|g" "$stage/vendor-config.toml" > "$stage/.cargo/config.toml"
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -C "$stage" -cf - . | xz -T2 -4 > record-cargo-vendor-camera.tar.xz
```

Upload the archive with the next release and update its URL and SHA-256 in `org.enzimos.Record.json` together. The LLVM 21 SDK extension supplies libclang and its resource headers for `libspa-sys` bindgen.
