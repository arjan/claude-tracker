# claude-tracker — Makefile

BIN     := claude-tracker
PREFIX  ?= $(HOME)/.local
CARGO   ?= cargo
RELEASE := target/release/$(BIN)

.PHONY: all build release run test clippy fmt fmt-check check install uninstall clean

all: release

build:
	$(CARGO) build

release:
	$(CARGO) build --release

run: release
	./$(RELEASE)

test:
	$(CARGO) test --release

clippy:
	$(CARGO) clippy --release

fmt:
	$(CARGO) fmt

fmt-check:
	$(CARGO) fmt -- --check

check: fmt-check clippy test

install: release
	install -D -m 0755 $(RELEASE) $(DESTDIR)$(PREFIX)/bin/$(BIN)

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/$(BIN)

clean:
	$(CARGO) clean
