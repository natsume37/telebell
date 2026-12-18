#!/bin/zsh
# Build all eight binaries on a macOS builder with the Rust targets already installed.
set -eu
cd "${0:A:h:h}"
: "${LLVM_MINGW:?set LLVM_MINGW to the LLVM-MinGW UCRT toolchain directory}"
: "${CARGO_HOME:=$HOME/.cargo}"
export CARGO_TARGET_DIR="$PWD/target"
if [[ "$PWD$LLVM_MINGW$CARGO_HOME" == *" "* ]]; then
    echo "Cross-compiler flag paths must not contain spaces" >&2
    exit 1
fi
for cpu in x86_64 aarch64; do
    cc="$LLVM_MINGW/bin/$cpu-w64-mingw32-clang"
    export "CC_${cpu}_pc_windows_gnullvm=$cc"
    export "AR_${cpu}_pc_windows_gnullvm=$LLVM_MINGW/bin/$cpu-w64-mingw32-ar"
    export "CARGO_TARGET_${(U)cpu}_PC_WINDOWS_GNULLVM_LINKER=$cc"
    # Keep libunwind.a ahead of the import library so no private DLL is required.
    lib="$CARGO_TARGET_DIR/static-unwind/$cpu"
    mkdir -p "$lib"
    cp "$LLVM_MINGW/$cpu-w64-mingw32/lib/libunwind.a" "$lib/"
    for kind in apple_darwin unknown_linux_gnu unknown_linux_musl pc_windows_gnullvm; do
        flags="--remap-path-prefix=$PWD=/build --remap-path-prefix=$CARGO_HOME/registry/src=/cargo"
        if [[ "$kind" == pc_windows_gnullvm || "$kind" == unknown_linux_musl ]]; then
            if [[ -n "${EXTRA_SYSROOT:-}" ]]; then
                flags="--sysroot=$EXTRA_SYSROOT $flags"
            fi
        fi
        if [[ "$kind" == pc_windows_gnullvm ]]; then
            flags="$flags -C link-arg=-static -Lnative=$lib -Ctarget-feature=+crt-static"
        fi
        export "CARGO_TARGET_${(U)cpu}_${(U)kind}_RUSTFLAGS=$flags"
        export "CFLAGS_${cpu}_$kind=-ffile-prefix-map=$PWD=/build"
    done
done

cargo build --release --locked --target x86_64-apple-darwin --target aarch64-apple-darwin
cargo build --release --locked --target x86_64-pc-windows-gnullvm --target aarch64-pc-windows-gnullvm
cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.28 --target aarch64-unknown-linux-gnu.2.28
cargo zigbuild --release --locked --target x86_64-unknown-linux-musl --target aarch64-unknown-linux-musl
