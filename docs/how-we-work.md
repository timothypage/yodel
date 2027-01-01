# How we work

Yodel is built one version at a time. Each version has a goal, a written design,
a task list, and, from v3 on, one pull request.

[DESIGN.md](../DESIGN.md) holds the overall plan and roadmap. Each version has a
directory, `docs/specs/vN-short-name/`, with a `design.md` and a `tasks.md`.
[v2](specs/v2-channels-history/) is a good example to copy from.

## The life of a version

1. **Branch** from `main`, named like the spec directory: `v3-tauri-ui`.
2. **Design.** Write `design.md` and talk it through until the open questions are
   settled, or listed with a reason they can wait.
3. **Plan.** Write `tasks.md`. Commit both, and open a **draft** pull request.
   No code before this point, apart from throwaway experiments that answer a
   design question.
4. **Build**, one task at a time, in order.
5. **Accept.** Work through the acceptance checklist, then mark the pull request
   ready.
6. **Merge**, and update the roadmap if the plan has changed.

## design.md

Says what we are building and why. Leave out sections that don't apply.

| Section | What it is for |
|---------|----------------|
| Goal | What people can do afterwards, ending in a one-sentence **definition of done** |
| Scope | What is in, and what is deliberately out, with the version it moves to |
| Decisions | A numbered table of question, decision, and why, including what the choice costs |
| The design itself | Usually a section per crate: types, behavior, and what happens when things fail |
| Dependencies | Each new crate, and why we need it |
| Testing | What is automated, and what needs a person |
| Build order | Steps that each leave everything working |
| Acceptance checklist | How we will know the definition of done is met |
| Known debts | Shortcuts we chose, and when we expect to fix them |

## tasks.md

Turns the design into steps. Each task:

- is roughly one commit, and leaves everything working
- has checkboxes for the work, including its tests
- warns about traps we can already see
- ends with **Done when**: something you can check, not "the code is written"

The last tasks are always docs and acceptance. Mark checks that need a person, as
🎧 does for listening.

## Working on a task

- Read the design and the task first. If they have a gap or turn out to be wrong,
  fix the document in the same commit as the code, and say so.
- Tick boxes in the commit that does the work. Only tick what was actually
  checked. If something is put off, leave it unticked and write down why.
- Before committing, these must be clean:

  ```
  cargo fmt --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  ```

  GitHub runs the same checks on every pull request and on `main`.

- Commit subjects say what changed, such as "Add channels to the CLI". Use the
  body for anything surprising.

## Pull requests

- One per version. It stays a draft until acceptance is done.
- The description has the goal, a link to the design, anything that turned out
  differently, and what was checked by hand.
- Push after each task, so the pull request shows progress and can be reviewed
  one commit at a time.
- The checks on GitHub must pass before merging.
- Merge with a **merge commit**, not a squash. That keeps one commit per task,
  and still groups the version.
- Anything that needs deploying is deployed from the branch before merging, so
  `main` only gets versions that have run for real.
- Small fixes and docs that don't belong to a version can go straight to `main`.

## Working with an AI assistant

- Tim settles the design decisions, and does the checks that need a person.
- The assistant says what it checked and what it didn't.
- It asks before committing, pushing, or merging, unless told to go ahead.
- Notes about servers live in `notes/`, which is not in git.
