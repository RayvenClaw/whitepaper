# whitepaper

Read `openspec/project.md` first: goals, conventions, and how changes are made.

## The app can do what the web UI can

Everything that works in the web UI must work in the mobile app (`mobile/`) and be possible to do from there. Whoever adds
or changes something in `frontend/` does the same in `mobile/`, in the same change.

`cd frontend && npm test` checks this and names what the app lacks. Build it there; `mobile/parity.json` is no place for
excuses. The full rule, with its few exceptions: `openspec/project.md`.
