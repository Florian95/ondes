# Ondes agent guide

How to work in this repository. What the code does, read it in the code.
[CONTRIBUTING.md](CONTRIBUTING.md) holds the product boundaries; they apply
here too.

## Principles

These come before the rest of this file.

- **KISS.** The simplest change that does what was asked. No option, layer or
  case added "just in case". What egui, fastframe or the standard library
  already do is not rewritten.
- **DRY.** Before writing, search for what exists (`rg` the domain word:
  room, queue, favourite, service) and go through it, extending it rather
  than writing a second one. A rule, a computation, a label or a speaker call
  exists once. Two blocks that say the same thing are merged before one of
  them misses a change; two blocks that will change for different reasons
  stay apart.
- **Sized for the project.** One person, a few Macs, a house of speakers.
  A case that cannot happen at that scale is not guarded against.
- **Readable first.** Code a person reads without help. A long comment
  explaining a rare case points to a case worth removing.
- **Stay in scope.** Do not broaden a task into neighbouring features or a
  general refactor. Keep existing behaviour unless the task changes it. A
  defect found on the way is reported at the end, not fixed in the same diff.

## Keep the structure

Before adding code, read the modules next to the change and understand how
they split the work: which thread talks to the speakers, which one to the
music services, how a view asks for something and how the answer comes back.
New code follows that split. Do not create a new layer, a parallel path to
the same goal, or a module that duplicates one that exists. If the change
does not fit the structure, stop and ask rather than bending it.

The window never waits on the network. A view that needs a speaker or a
service goes through the path the existing views use.

## Questions before coding

- Read the request and this file. List what is ambiguous, not decided, in
  conflict with a rule here, or what changes a visible text, a setting or
  stored data. Ask those questions at once, short, each with the recommended
  option first.
- Do not ask what the code or this file already settles.
- A value that could be tuned (delay, threshold): ask whether it is a
  constant or a setting. A new setting needs approval; prefer a good default
  or a shortcut.
- End the task with the points left open, each with its recommended option.

## Code

- An established crate before a hand-written version of the same thing; a
  new dependency is asked for first. Dependencies come from crates.io or from
  the pinned fastframe tag.
- Names say what they hold (`room`, `group`, not `data` or `item`).
- No constant for a value used once.
- A public function arrives with its first caller in the app; tests do not
  count.
- Comments are rare: what the code cannot say (a protocol quirk, the reason
  for an unexpected choice), in one or two lines, describing the present, not
  the history of the change.
- Interface text goes through `crate::i18n::l(...)` with every supported
  language written by hand. Persisted keys and ids never depend on the
  language. Logs are not translated.
- No em dash or en dash, in code or text.
- Before finishing, reread the diff and look for what repeats.

## Tests

- A change arrives with its tests; a fix arrives with a test that fails on
  the old code. Parsing (SOAP, DIDL, stream headers), history and the demo are
  where tests live today.
- A test checks observable behaviour, with the expected value written out,
  not recomputed with the code's own formula. No test of deleted code, no test
  that depends on order or global state.
- No real network call in a test. Tests run in the default language.
- Never weaken a lint, delete a test or add an `allow` to make CI pass.

## Interface

- An internal refactor is not a redesign. Moving controls, regrouping menus,
  changing panel sizes, spacing or visual hierarchy is a redesign, and needs
  the maintainer's approval of the visual change.
- Look at a visible change with `--demo`, in light and dark, in every
  interface language, at the window's usual sizes. No label cut off with "…".
- Captures for a review go in the pull request, never in the repository.

## Private data

The service tokens live in `~/Library/Application Support/Ondes/comptes.tsv`.
Never print, log or read that file. Never capture the real window for
something that leaves the Mac: use `--demo`, which moves HOME to a temporary
folder. Never log a service token.

## Git

- Work on `main`, one topic per commit, each one compiling and passing the
  checks. Keep `main` linear, no merge commits.
- Commit and push only when asked. Never mention an AI tool as author.
- Subject: `<type>: <gitmoji> <summary>`. `type` is one of `feat`, `fix`,
  `docs`, `style`, `test`, `chore`, `perf`; the emoji comes from
  [gitmoji](https://gitmoji.dev). The summary is in English, imperative,
  lowercase, under 50 characters, without a final period, and says why.
  Example: `fix: 🐛 keep the queue when a room leaves the group`.
- Optional body after a blank line: one bullet per change, each starting
  with a gitmoji.
- Not the word `refactor`: name the change (extract, rename, simplify).

## Definition of done

- `cargo fmt --all --check`, `cargo clippy --locked --release --all-targets
  -- -D warnings` and `cargo test --locked --release` pass.
- README and site updated when user-visible behaviour, settings, files or
  network access change.
- Say what was run and what was only compiled or reasoned about (real
  speakers, demo, notarization).
