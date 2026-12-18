# The module crate: wittyplay

The module program: `api/`, `rpc/` and `ui/` of the Go module, as route groups of the crate `crates/wittyplay`.
How a group is ported is in [RULES.md](RULES.md) ("Porting a group of routes").

## Decisions

- Routes answer Go's JSON and Go's error words; errors are problems that also carry Go's `error` field.
- Admin settings come from the server (`settings.json`), read once and forgotten on `settings.changed`.
- Migrations keep the Go version numbers (1–9), so a Go database opens as it is.
- `api::PENDING` lists the `api.json` operations not ported yet; it is empty when the port is done.

## Go to Rust

| Go | Rust |
|---|---|
| `api.App`, `api.Get` | `app::App`, `App::new` (the database opens on first use) |
| `App.Config`, `App.SetConfig` | `App::config`, `App::set_config` |
| `App.configText` (for admin settings) | `App::settings.text` |
| `writeJSON`, `writeErr`, `readJSON`, `pathInt`, `who` | `web::reply`, `web::Fail`, `web::body`, `web::path_int`, `web::Who::of` |
| `adminRoute` | `Who::admin_only` |
| `coreFixesOn`, `handleCoreFixes` | `api::gaming::core_fixes_on`, `do_core_fixes` |

## Tests

| Go | Rust |
|---|---|
| (new) | `api::tests::every_operation_has_a_route`, `concrete_fills_parameters` |
| config round trip | `app::tests::config_round_trip`, `no_folder_is_unavailable` |
| configText | `settings::tests::values_read_as_go_did`, `read_once_until_changed` |
| core fixes route | `api::gaming::tests::core_fixes_for_administrators` |

## Gaps

- 181 of 182 operations are still on `api::PENDING`.
