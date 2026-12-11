# Contributing to Ondes

Ondes is a small native Sonos remote for the Mac and Linux. Changes should
make it better at controlling speakers that already work, without adding a
hosted backend, telemetry or a browser engine.

## Before opening an issue

Search open and closed issues first. For a bug, use the bug form: the Ondes
version, your macOS version or your Linux distribution and desktop, the Sonos
models involved, the exact steps and what you expected. Run Ondes from a
terminal with `RUST_LOG=ondes=debug` to get a log.

For a feature, describe the problem you have before the solution you
imagine. Discuss large changes in an issue before writing code.

What stays out of scope:

- Setting up speakers, updating them, Trueplay and alarms. The Sonos app does
  them and Ondes does not try to replace it there.
- An Ondes server, an account, analytics or telemetry of any kind.
- Anything that plays through a music service account other than the one
  linked to the speakers.

Never post a screenshot of your own house. Room names, what you listen to
and your history are personal. Use the demo house (`--demo`, see
[DEMO.md](DEMO.md)), or crop and redact the capture.

## Design principles

1. **Native and fast.** The window never waits on the network. Speaker calls
   go through `engine.rs`, music service calls through `library.rs`.
2. **Shown only when certain.** A format, a battery level or a codec appears
   when Ondes knows it, and nothing appears otherwise.
3. **The speakers are the truth.** Ondes reads the state back from the
   players instead of guessing what a command did.
4. **Small dependency surface.** A new crate needs a concrete benefit worth
   its build time and maintenance.
5. **Private data stays on the computer.** Never log service tokens. The
   history leaves the Mac only through the user's own iCloud Drive, and only
   when they turn sharing on.

## Pull requests

Keep each pull request to one change. Explain why it belongs in Ondes, what
changed and how you tested it, with real speakers or the demo.

Every interface text goes through `crate::i18n::l(...)`, written by hand in
every language the interface supports. Review asks for the missing one when a
pull request leaves a language out.

Code changes should include tests for behaviour that can regress.
Hand-written and AI-assisted changes follow the same rules. The author
understands every line and answers review comments with specific reasoning.

### Screenshots

A pull request that changes what the app looks like needs before-and-after
captures in its description, taken with the demo, in light and dark. Do not
commit them. The repository only holds the images the site uses.

### Checks

Run what CI runs before submitting:

```sh
cargo fmt --all --check
cargo clippy --locked --release --all-targets -- -D warnings
cargo test --locked --release
```

By contributing, you agree that your contribution is licensed under the
project's MIT License.
