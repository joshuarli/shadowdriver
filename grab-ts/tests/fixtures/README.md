# Contract fixtures

`urlx.json` and `robots.json` are loaded by `tests/urlx_test.ts` and
`tests/robots_test.ts`. They pin URL/path normalization and robots parsing
results. `golden/` contains captured mirror expectations and their isolated
virtual-host origins. `capture-*` directories feed the real-browser local
contracts for reveal, readiness deadlines, geometry, concurrency, and resume.
