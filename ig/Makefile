PORT ?= 8080
PNPM ?= pnpm

.PHONY: sync typecheck build-site site

sync:
	$(PNPM) install --frozen-lockfile
	($(PNPM) --dir ../ts install --frozen-lockfile)

typecheck: sync
	$(PNPM) run typecheck

build-site: sync
	$(PNPM) run start -- build

site: build-site
	$(PNPM) run serve -- $(PORT)
