PREFIX  ?= $(HOME)/.local
BINDIR  ?= $(PREFIX)/bin
GO      ?= go
LDFLAGS ?= -s -w
BIN      = regle

.PHONY: all build install uninstall test clean

all: build

build: bin/$(BIN)

bin/$(BIN): FORCE
	@mkdir -p bin
	$(GO) build -trimpath -ldflags="$(LDFLAGS)" -o $@ ./cmd/$(BIN)

install: build
	install -d "$(DESTDIR)$(BINDIR)"
	install -m 755 "bin/$(BIN)" "$(DESTDIR)$(BINDIR)/$(BIN)"

uninstall:
	rm -f "$(DESTDIR)$(BINDIR)/$(BIN)"

test:
	$(GO) test -v ./...

clean:
	rm -rf bin

FORCE:
