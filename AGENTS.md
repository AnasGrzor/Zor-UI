# Project instructions

Read and follow `CLAUDE.md` for the project's existing rules.

## Verify every change before reporting completion

Every change requires fresh verification after the final edit. Do not report completion based only on compilation, passing tests, an old build, or checks run before the last edit.

For changes to the application:

1. Add or update tests that exercise the changed behavior and would catch the original problem. Run them against the final code, along with the relevant regression tests.
2. Produce a new build containing the final changes. Verify the executable path and build freshness so you cannot accidentally run an older copy.
3. Run that new build and exercise the changed feature through the same path the user uses. A build command, unit tests, or a static screenshot alone does not verify an interaction.
4. Inspect the actual result. For UI changes, check the rendered layout and interactions, including switching tabs, editing controls, keyboard navigation, and affected window sizes where relevant. For other changes, check the real inputs, outputs, and side effects.
5. Read the logs from that run and investigate errors or unexpected behavior. Follow the existing headless-process rule when choosing how to run verification.
6. Fix failures and repeat the affected tests, build, and runtime checks after any further code change. Evidence from an earlier version does not verify the final version.

For Zor UI changes, run `cargo build --profile dev --bin zorui` from `native/zor-ui` and exercise the changed feature in `target/debug/zorui.exe`. The repo-wide Codex and Claude Code hooks run the same build on every Stop and SubagentStop event. Cargo reuses the cached build on unchanged turns.

Every Zor UI installation must use an optimized executable, including local installs for testing. For a local install, run `cargo build --locked --profile dev-release --bin zorui` from `native/zor-ui` and install `target/dev-release/zorui.exe`. The `dev` profile is for verification only. Before starting the installed app, verify that `%LOCALAPPDATA%\zor-ui\zorui.exe` matches the optimized build by SHA-256.

For shipping, build and package with `scripts/build-release.ps1`. Verify the public release executable and read its log before publishing.

Before returning to the user, state what you ran and what you observed in the new build. "It compiles" and "tests pass" are supporting evidence only; neither is an acceptable completion claim by itself. Never claim runtime verification you did not perform.

If verification is blocked, continue any checks you can perform and report the specific blocker and unverified behavior. Do not call the task complete or substitute a claim that tests passed.

For changes that do not affect an executable, such as project instructions, verify the saved artifact directly and check that its contents implement the request. Do not claim to have verified application behavior through a documentation edit.
