SHELL := /bin/bash
REPO  := $(shell pwd)
ISO   := $(firstword $(wildcard kola-os-*.iso))

.PHONY: all env setup verify build test clean reset lint rust rust-test rust-smoke

all: build

env setup:
	./env/bootstrap.sh

verify:
	./env/verify.sh

build: verify
	./env/enter.sh

test:
	./test/qemu.sh $(ISO)

reset:
	./env/reset.sh

# Native build + tests of the Rust tools (needs cargo on the host; the ISO build
# itself compiles them inside the Debian 12 chroot).
rust:
	cd rust && cargo build --release --locked --offline

rust-test:
	cd rust && cargo test --locked --offline

rust-smoke: rust
	./test/rust-smoke.sh

clean:
	rm -f kola-os-*.iso kola-os-*.iso.*
	rm -rf binary cache .tmp rust/target config/includes.chroot/usr/local/bin
	mkdir -p logs
	mv -f build-*.log logs/ 2>/dev/null || true

lint:
	bash -n build.sh env/*.sh test/*.sh auto/config auto/build auto/clean
	find config/hooks -type f -name '*.hook.chroot' -exec sh -n {} \;
	bash -n test/rust-smoke.sh
	@echo "syntax OK"
