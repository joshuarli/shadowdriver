PORT ?= 8080

.PHONY: bootstrap sync typecheck build-site site

bootstrap:
	deno task bootstrap

sync:
	pnpm install
	(cd ../ts && pnpm install)

typecheck:
	pnpm typecheck

build-site:
	pnpm start build

site: build-site
	pnpm serve $(PORT)
