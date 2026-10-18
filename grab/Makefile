.PHONY: clean clean-browser

clean: clean-browser
	rm -f .deno.types.d.ts

clean-browser:
	test -n "$(HOME)"
	rm -rf -- "$(HOME)/.cache/grab/profile-chromium"
