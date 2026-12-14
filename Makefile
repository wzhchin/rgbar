# Run rgbar, or build the Linux package.

ARGS ?=
PKGDEST ?= $(CURDIR)/target/package

CARGO ?= cargo

.PHONY: run package-linux

run:
	$(CARGO) run --locked -- $(ARGS)

package-archlinux:
	mkdir -p $(abspath $(PKGDEST))
	cd packaging && PKGDEST=$(abspath $(PKGDEST)) makepkg -f --noconfirm
