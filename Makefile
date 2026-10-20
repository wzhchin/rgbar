SHELL := /usr/bin/env bash
.SHELLFLAGS := -euo pipefail -c

PREFIX     ?= /usr
DESTDIR    ?=
BINDIR     ?= $(PREFIX)/bin
CARGO      ?= cargo
CARGOFLAGS ?= --locked --release
FEATURES   ?=
MAKEPKGFLAGS ?= -f

CARGO_TARGET_DIR ?= target
export CARGO_TARGET_DIR

ifeq ($(FEATURES),)
CARGO_FEATURE_ARGS :=
else
CARGO_FEATURE_ARGS := --features $(FEATURES)
endif

HOST_TARGET ?= $(shell rustc -vV | sed -n 's/^host: //p')
VERSION     := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
DIST_NAME   := rgbar-$(VERSION)
DIST_TAR    := $(DIST_NAME).tar.gz
BIN         := $(CARGO_TARGET_DIR)/release/rgbar
SUBMODULE   := lib/chin-tools/crates/chin-tools/Cargo.toml

.DEFAULT_GOAL := help

.PHONY: help all fetch build install install-bin uninstall check clean dist package srcinfo submodule

help:
	@printf '%s\n' \
	  'Targets:' \
	  '  help       Show this help (default)' \
	  '  build      Build release binary' \
	  '  fetch      Fetch Cargo deps (makepkg prepare)' \
	  '  install    Install to DESTDIR/PREFIX (default PREFIX=/usr)' \
	  '  uninstall  Remove installed binary' \
	  '  check      Not runnable (#![no_main] bin; cargo test starts GTK)' \
	  '  dist       Source tarball including chin-tools submodule' \
	  '  package    dist + makepkg in packaging/' \
	  '  srcinfo    Regenerate packaging/.SRCINFO' \
	  '  clean      cargo clean and packaging artifacts' \
	  '' \
	  'Variables:' \
	  '  PREFIX=$(PREFIX)  DESTDIR=$(DESTDIR)  FEATURES=$(FEATURES)' \
	  '  CARGOFLAGS=$(CARGOFLAGS)'

all: build

submodule: $(SUBMODULE)

$(SUBMODULE):
	git submodule update --init --recursive

fetch: submodule
	$(CARGO) fetch --locked --target "$(HOST_TARGET)"

build: submodule
	$(CARGO) build $(CARGOFLAGS) $(CARGO_FEATURE_ARGS)

install: build install-bin

install-bin:
	install -Dm755 "$(BIN)" "$(DESTDIR)$(BINDIR)/rgbar"

uninstall:
	rm -f "$(DESTDIR)$(BINDIR)/rgbar"

check:
	@printf '%s\n' 'skipped: #![no_main] bin; cargo test starts GTK main and can hang.' >&2

dist: submodule
	rm -rf "$(DIST_NAME)" "$(DIST_TAR)"
	mkdir -p "$(DIST_NAME)"
	git ls-files --cached --others --exclude-standard -z \
	  | grep -z -Ev '^(lib/chin-tools|\.vscode|packaging/)' \
	  | tar --null --no-recursion -T - -cf - \
	  | tar -x -C "$(DIST_NAME)"
	git submodule foreach --quiet \
	  'git archive --prefix="$$displaypath/" HEAD | tar -x -C "$(abspath $(DIST_NAME))"'
	tar --owner=0 --group=0 --numeric-owner -czf "$(DIST_TAR)" "$(DIST_NAME)"
	rm -rf "$(DIST_NAME)"
	printf 'wrote %s\n' "$(DIST_TAR)"

package: dist
	pkgver=$$(sed -n 's/^pkgver=//p' packaging/PKGBUILD); \
	if [[ $$pkgver != $(VERSION) ]]; then \
	  printf 'pkgver %s != Cargo.toml %s\n' "$$pkgver" "$(VERSION)" >&2; \
	  exit 1; \
	fi
	cp -f "$(DIST_TAR)" packaging/
	cd packaging && makepkg $(MAKEPKGFLAGS)

srcinfo:
	cd packaging && makepkg --printsrcinfo > .SRCINFO

clean:
	$(CARGO) clean
	rm -rf packaging/pkg packaging/src packaging/$(DIST_TAR)
	rm -f packaging/*.pkg.tar.* "$(DIST_TAR)"
