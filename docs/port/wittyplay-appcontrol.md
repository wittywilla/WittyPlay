# wittyplay-appcontrol

Ports Go `appcontrol/`. Unsafe is allowed (`#![allow(unsafe_code)]`) for the registry and WinVerifyTrust calls, each with a `// SAFETY:` line. `windows-sys` on Windows; other systems have a stub.

## Names

| Go | Rust |
|---|---|
| `Off`, `On`, `Evaluation` | `OFF`, `ON`, `EVALUATION` |
| `State()` | `state()` |
| `currentState` (test seam) | `check_install_in(state, ...)` |
| `Words` | `words` |
| `IsPE` | `is_pe` |
| `Unsigned` | `unsigned` (sorted, `/` separators) |
| `Blocked{What, Files, Ran, Fix}`, `Error()` | `Blocked{what, files, ran, fix}`, `Display` (same words) |
| `CheckInstall` | `check_install` -> `Result<(), CheckError>` (`Blocked` or `Check`, "checking the signatures of ...") |
| `Explain(err, path, fix)` | `explain(&err, path, fix) -> Option<Blocked>`; `None` means keep the original error |
| `state`, `verify`, `policyBlock`, `canVerify` | `windows.rs` / `other.rs`: `state`, `verify`, `is_policy_errno`, `CAN_VERIFY` |

## Tests

| Go test | Rust test |
|---|---|
| `TestIsPE` | `tests::is_pe_by_content_not_name` (plus `is_pe_reads_the_signature_the_header_points_to`, new) |
| `TestUnsigned` | `tests::unsigned_lists_what_is_not_signed` |
| `TestBlockedWords` | `tests::blocked_words` (plus `blocked_words_for_a_start_that_was_refused`, `words_for_each_state`, new) |
| `TestPolicyBlock` (Windows) | `tests::windows_only::policy_block_names_a_refused_start` |
| `TestState` (Windows) | `tests::windows_only::state_reads_as_one_of_three` |
| `TestSignedPasses` (Windows) | `tests::windows_only::signed_passes` |

## Parity rows

None in `parity/wittyplay.md`; SYS-239 and SYS-240 in `parity/system.md` are `full` here.

## Gaps

Windows tests compile for `x86_64-pc-windows-msvc` but did not run here. The `Explain(nil)` case has no Rust form (it takes a reference); a "nil" is simply not calling it.
