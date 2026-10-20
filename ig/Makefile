PORT ?= 8080
PNPM := ../.work/pnpm/bin/pnpm

.PHONY: bootstrap sync typecheck build-site site

bootstrap:
	$(MAKE) -C .. pnpm-bootstrap

sync: bootstrap
	$(PNPM) install --frozen-lockfile
	($(PNPM) --dir ../ts install --frozen-lockfile)

typecheck: sync
	$(PNPM) typecheck

build-site: sync
	$(PNPM) start build

site: build-site
	$(PNPM) serve $(PORT)
