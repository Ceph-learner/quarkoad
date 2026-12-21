#!/usr/bin/env bash
export BUILD_ROOT="/home/deck/workspace/.quarkoad-build"
mkdir -p \
  "$BUILD_ROOT/tmp" \
  "$BUILD_ROOT/target" \
  "$BUILD_ROOT/xwin" \
  "$BUILD_ROOT/bin" \
  "$BUILD_ROOT/tools" \
  "$BUILD_ROOT/zig-cache" \
  "$BUILD_ROOT/zig-local-cache" \
  "$BUILD_ROOT/npm-cache" \
  "$BUILD_ROOT/pnpm-store"

export TMPDIR="$BUILD_ROOT/tmp"
export CARGO_TARGET_DIR="$BUILD_ROOT/target"
export XWIN_CACHE_DIR="$BUILD_ROOT/xwin"
export XWIN_ARCH="x86_64"
export ZIG_GLOBAL_CACHE_DIR="$BUILD_ROOT/zig-cache"
export ZIG_LOCAL_CACHE_DIR="$BUILD_ROOT/zig-local-cache"
export NPM_CONFIG_CACHE="$BUILD_ROOT/npm-cache"
export npm_config_registry="https://registry.npmmirror.com"
export PNPM_STORE_DIR="$BUILD_ROOT/pnpm-store"
export npm_config_store_dir="$BUILD_ROOT/pnpm-store"

export RUSTUP_HOME="$HOME/.rustup"
export CARGO_HOME="$HOME/.cargo"
export RUSTUP_DIST_SERVER="https://rsproxy.cn"
export RUSTUP_UPDATE_ROOT="https://rsproxy.cn/rustup"
export CARGO_BUILD_JOBS=4

# Ensure domestic mirrors go direct without proxy hops
DOMESTIC_NO_PROXY="rsproxy.cn,registry.npmmirror.com,npmmirror.com,mirrors.aliyun.com,mirrors.ustc.edu.cn,mirrors.tuna.tsinghua.edu.cn"
export NO_PROXY="${NO_PROXY:+${NO_PROXY},}${DOMESTIC_NO_PROXY}"
export no_proxy="${no_proxy:+${no_proxy},}${DOMESTIC_NO_PROXY}"

export PATH="$BUILD_ROOT/bin:$HOME/.cargo/bin:/home/deck/deck-node/apps/node-v22.23.5-linux-x64/bin:$BUILD_ROOT/tools/llvm-23.1.8/bin:/home/deck/deck-node/apps/zig-0.17.1:$PATH"
