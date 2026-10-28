# Finalization fixture

This local Chromium fixture exercises grab's built-in final mirror stage. It
contains a profitable JPEG, an alpha PNG, image references in HTML/CSS and a
nested page, plus a deliberately invalid `.jpg` that must remain intact.

The expected mirror is generated only with `GRAB_UPDATE_GOLDENS=1`. Its
`_grab/diagnostics/` report is intentionally asserted separately because it is
operational audit data rather than user mirror content.
