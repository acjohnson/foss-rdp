.DEFAULT_GOAL := help
SHELL := /bin/bash
RUST_VERSION ?= 1.100.1
FLUTTER_REF ?= stable
export RUST_VERSION FLUTTER_REF ACCEPT_ANDROID_SDK ACCEPT_APPLE_SDK ANDROID_NDK_VERSION SERVER
LOCAL = bash scripts/local-ci.sh
SERVER ?=

.PHONY: help check build test test-rust test-python test-linux test-audio test-wayland \
        test-encoder test-viewer replay-smoke replay-live build-windows build-macos \
        build-ios-rust test-flutter build-flutter-linux build-android

help:
	@printf '%s\n' \
	  'Dockerized local development (make + Docker; replay also needs Python 3):' \
	  '  make check                Rust formatting and Clippy' \
	  '  make test                 Rust workspace and Python tests' \
	  '  make build                Release Linux server, GL viewer and FFI' \
	  '  make test-linux           Linux runtime groups below, sequentially' \
	  '  make test-viewer          X11 stream, viewer, decode-window and recording tests' \
	  '  make test-wayland         Headless sway capture and labwc input' \
	  '  make test-audio           Private PulseAudio and PipeWire sinks' \
	  '  make test-encoder         Live byte-budget, tuning, parallelism, skip probes' \
	  '  make replay-smoke         Offline OpenH264/x264 Docker replay via Xvfb' \
	  '  make replay-live SERVER=HOST:PORT  Interactive 30-second recording and replay' \
	  '  make build-windows        Cross-build Rust server/viewer (x86-64 MinGW)' \
	  '  make build-macos          Cross-build/package Rust server/viewer (requires SDK terms)' \
	  '  make build-ios-rust       ARM64 iOS Rust FFI archive only (requires SDK terms)' \
	  '  make test-flutter         Flutter analyze and tests' \
	  '  make build-flutter-linux  Flutter Linux release + native Rust library' \
	  '  make build-android ACCEPT_ANDROID_SDK=1  Flutter APK + ARM64/x86-64 Rust FFI'

check:
	$(LOCAL) rust-ci bash -ec 'cargo fmt --all -- --check; cargo clippy --locked --workspace --all-targets -- -D warnings'

test: test-rust test-python

test-rust:
	$(LOCAL) rust-ci cargo test --locked --workspace

test-python:
	$(LOCAL) rust-ci python3 -m unittest discover -s scripts -p 'test_*.py'

build:
	$(LOCAL) rust-ci cargo build --locked --release -p foss-rdp-server -p foss-rdp-client -p foss-rdp-ffi --features foss-rdp-client/native-gl

test-linux:
	$(MAKE) test-viewer
	$(MAKE) test-wayland
	$(MAKE) test-audio
	$(MAKE) test-encoder

test-viewer: build
	$(LOCAL) rust-ci bash -ec 'cargo build --locked --release -p foss-rdp-server --example decode_feed; xvfb-run -a -s "-noreset -screen 0 1280x720x24" python3 scripts/test-stream-baseline.py; python3 scripts/test-rust-viewer-timing.py; python3 scripts/test-rust-decode-window.py; python3 scripts/test-rust-frame-aware.py; mkdir -p baseline-results; xvfb-run -a -s "-noreset -screen 0 640x480x24" bash scripts/test-live-video-replay.sh "$$(mktemp -d baseline-results/local-record.XXXXXX)"'

test-wayland: build
	$(LOCAL) rust-ci bash -ec 'bash scripts/test-wayland-headless.sh; bash scripts/test-labwc-headless.sh'

test-audio: build
	$(LOCAL) rust-ci bash -ec 'cargo test --locked -p foss-rdp-core --lib --no-run; python3 scripts/test-linux-audio.py; FRDP_AUDIO_BACKEND=pipewire python3 scripts/test-linux-audio.py'

test-encoder: build
	$(LOCAL) rust-ci bash scripts/local-encoder-tests.sh

replay-smoke:
	python3 scripts/local-video-replay.py --headless

replay-live:
	@test -n "$$SERVER" || { echo 'Usage: make replay-live SERVER=HOST:PORT' >&2; exit 2; }
	python3 scripts/local-video-replay.py --record "$$SERVER"

build-windows:
	$(LOCAL) windows-cross cargo build --locked --release --target x86_64-pc-windows-gnu -p foss-rdp-server -p foss-rdp-client -p foss-rdp-ffi

build-macos:
	@test "$$ACCEPT_APPLE_SDK" = 1 || { echo "Review the Apple SDK terms, then pass ACCEPT_APPLE_SDK=1" >&2; exit 2; }
	$(LOCAL) apple-cross bash -ec 'mkdir -p .local-ci/apple; out=$$(mktemp -d .local-ci/apple/macos.XXXXXX); bash scripts/apple/build-macos-native.sh "$$PWD/$$out"; bash scripts/apple/package-macos-native.sh "$$PWD/$$out"'

build-ios-rust:
	@test "$$ACCEPT_APPLE_SDK" = 1 || { echo "Review the Apple SDK terms, then pass ACCEPT_APPLE_SDK=1" >&2; exit 2; }
	$(LOCAL) apple-cross bash -ec 'mkdir -p .local-ci/apple; out=$$(mktemp -d .local-ci/apple/ios.XXXXXX); bash scripts/apple/prepare-ios-sdk.sh "$$out"; bash scripts/apple/build-ios-rust.sh "$$out"'

test-flutter:
	$(LOCAL) flutter-ci bash -ec 'cd flutter; flutter pub get; flutter analyze; flutter test --reporter expanded'

build-flutter-linux:
	$(LOCAL) flutter-ci bash scripts/local-flutter-linux.sh

build-android:
	@test "$$ACCEPT_ANDROID_SDK" = 1 || { echo "Review the Android SDK terms, then pass ACCEPT_ANDROID_SDK=1" >&2; exit 2; }
	$(LOCAL) android-ci bash scripts/local-android-build.sh
