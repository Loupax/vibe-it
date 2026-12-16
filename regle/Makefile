PREFIX  ?= /usr/local
BINDIR  ?= $(PREFIX)/bin
GO      ?= go
LDFLAGS ?= -s -w
BINS     = regle-gen regle-build

.PHONY: all build install uninstall test clean

all: build

build: $(addprefix bin/,$(BINS))

bin/%: FORCE
	@mkdir -p bin
	$(GO) build -trimpath -ldflags="$(LDFLAGS)" -o $@ ./cmd/$*

install: build
	install -d "$(DESTDIR)$(BINDIR)"
	for b in $(BINS); do \
		install -m 755 "bin/$$b" "$(DESTDIR)$(BINDIR)/$$b"; \
	done

uninstall:
	for b in $(BINS); do \
		rm -f "$(DESTDIR)$(BINDIR)/$$b"; \
	done

test:
	$(GO) test -v ./...

clean:
	rm -rf bin

FORCE:
