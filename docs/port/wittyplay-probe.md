# wittyplay-probe

Port of Go `cmd/wittyplay-probe` (19 files, plus its test page in `page/`). A library (`wittyplay_probe`) holds every
command and a thin `main.rs` wraps it in the `wittyplay-probe` binary. The test page (`index.html`, `probe.ts` and the
bundle `probe.js` that `scripts/build-probe.mjs` makes) moved to `crates/wittyplay-probe/page/` and is embedded with
`include_str!`. The Go is deleted; `cmd/wittyplay-probe` is gone.

Nothing could be compiled or run where this was written (the Mac holds no builds). Every file was read twice against the
signatures of the sibling crates instead. See [What could not be verified](#what-could-not-be-verified).

## What each command became

Every Go command is ported, with its flags and result formats. Nothing is dropped.

| Command | Result | Rust |
|---|---|---|
| `frames` | ported | `frames::frames`: runner started with `wittyplay_stream::runner::start_runner`, same control file (`shot`, `state FILE`, `load FILE`, `option K=V`, `hold B`, `release B`, a button name), `-options-out`, `-press`, `-every`, `-state` |
| `react` | ported | `react::react` |
| `run` | ported | `run::run` on the rig, results report and JSON lines as before |
| `soak` | ported | `soak::soak`; the table is kept, two columns are renamed (see decisions) |
| `chaos` | ported | `chaos::chaos`, including `-server-child` (this program starts itself and kills the child) |
| `sweep` | ported | `sweep::sweep`; same `sweepResult` JSON, verdicts and `-exercise` steps |
| `sheet` | ported | `sheet::sheet` |
| `cia` | ported | `sheet::cia`, over `wittyplay_core::threeds` |
| `install` | ported | `install::install`, over `wittyplay_cores::Manager` |
| `test-rom` | ported | `testrom::testrom` (`a7800`, `dc`) |
| `test-cia` | ported | `testcia::testcia` (`-still-marked`) |
| `cia-info` | ported | `ciainfo::cia_info` (`-hash`) |

The impairment (`relay`, `tcprelay`), the process readers, the GPU sampler, the screen watcher and the browser rig are ported
as their own modules. Go's `-v2` flag was already gone in Go and is not recreated.

## Go files to Rust files

| Go file | Rust |
|---|---|
| `main.go` | `lib.rs` (`run`, `usage`), `main.rs` |
| `frames.go` (and its `gameFlags`, presses, PNG writer) | `frames.rs`, `game.rs` |
| `react.go` | `react.rs` |
| `rig.go` | `rig.rs` (flags, game start, page server, browser), `flags.rs` (Go-style flag parser) |
| `run.go` | `run.rs`, `results.rs` (page results, report, JSON lines) |
| `soak.go` | `soak.rs` |
| `chaos.go` | `chaos.rs` |
| `sweep.go` | `sweep.rs`, `log.rs` (the tail of what the session logged), `mem.rs` (the in-memory viewer socket) |
| `relay.go` | `relay.rs` (UDP), `impair.rs` (the settings, the random numbers, the link) |
| `tcprelay.go` | `tcprelay.rs` |
| `proc_linux.go`, `proc_other.go`, `proc_windows.go` | `procs.rs` |
| `gpuload.go` | `gpuload.rs` |
| `screen.go` | `screen.rs` |
| `sheet.go` | `sheet.rs` |
| `install.go` | `install.rs` |
| `testrom.go` | `testrom.rs` |
| `testcia.go` (`testcia`, `buildNCCH`, `buildCIA`) | `testcia.rs` |
| `testcia.go` (`ciaInfo`, `sigSkipOf`, `cstr`, `zeroWord`, `magicWord`) | `ciainfo.rs` |
| the page's HTTP routes (`/`, `/probe.js`, `/stream`, `/results`, `/partial`, `/shot`, `/beat`) | `rig.rs`, with `http.rs` (a small HTTP/1.1 reader and writer) and `ws.rs` (the accepted WebSocket as a `wsv2::WebSocket`) |
| `page/` | `crates/wittyplay-probe/page/` |

Other crates reused rather than copied: `wittyplay-stream` (`Manager`, `Session`, `runner`, `frames::encode_png`, `wsv2`),
`wittyplay-ipc` (messages, `Load`, `Control`), `wittyplay-core` (`threeds`, `encrypted`, `traits`, `controls`),
`wittyplay-cores` (`Manager`, `Fetch`, `NativeVerify`), `wittyplay-engine` (button numbers) and, in tests, `wittyplay-gameid`.

## Decisions

- **Flags keep Go's reading rules** (`-name`, `--name`, `-name=value`, `-name value`, a switch given alone is on, reading stops at
  the first non-flag or `--`, `-h` prints the flags), so every command line that worked still does. `flags.rs` is 150 lines
  rather than a new dependency.
- **No unsafe code.** On Linux the readers use `/proc`; on macOS and FreeBSD they use `ps`; on Windows they use
  `powershell` and `tasklist`. Killing goes through `wittyplay_stream::runner::kill_runner`.
- **`soak` columns.** Go's `serverHeapMB` is now `serverMB` (this process's memory as the system sees it, since there is no
  garbage-collected heap to read) and `goroutines` is now `threads` (Linux `/proc` `Threads:`; 0 where it isn't read). The
  judge keeps the same slack (glass 3 ms, runner 32 MB, server 16 MB, encoder 32 MB, page 32 MB, threads 8, runner handles 16).
- **`sweep` clean exit.** Go read the text log for `the runner ended` with `err=<nil>`. The Rust session logs through `tracing`
  and says `game session ended` with `code="stopped"` when it ended because it was asked to; `clean_exit` looks for that line and
  for the absence of `did not stop in time` and of a warning from the runner. The log is read at info level.
- **`sweep` has no socket.** Go ran an `httptest` server and dialled it. Here `Session::serve_stream` is given one end of an
  in-memory pair and the viewer reads the other, which is the same code path without a port. It still asks for H.264 and PCM,
  keeps up to 256 MiB of video, decodes it with `ffmpeg -f h264 ... -f framecrc -` and counts the pictures.
- **The rig serves with a small HTTP reader** instead of a web framework: one request per connection, the head peeked so a
  `GET /stream` upgrade can be handed untouched to `tokio_tungstenite::accept_async`. `POST /stream` (the WebRTC offer) answers
  with the connection's description after `point_at_relay` has pointed the host candidates at the relay.
- **`install`** needs a way to download. `crates/wittyplay` is a binary, so its client can't be linked; `install.rs` has a
  small one with the same rules (public addresses only, checked at the moment of connecting; every redirect asked about; errors
  never repeat an address). The installer's download folder is `<cores-dir>/.install`, kept apart from where cores run because
  the installer deletes what is left in its download folder once a core is placed. A stand-in for the host's native verify moves
  the file into the cores folder.
- **Presses are sorted by time** before they are sent. Go sent them in the order given, so `-press a@9,b@3` waited for `a` first.
- **Result timestamps** (`at`) are UTC, RFC 3339. Go wrote local time.
- **`chaos -server-child`** reads one line `PIDS {json}` from the child's output, kills the child and checks that its runner is
  gone, as Go did. The child is this same program, found with `current_exe`.
- **The runner** defaults to the `wittyplay-game-runner` beside the executable, as the Go default was the one built along with it.
- **Tests that need a game, a browser, FFmpeg or the network are not part of `cargo test`.** The pure parts of each are (see the
  table). The `install` tests use a local server and a client that doesn't apply the public-address rule; one test checks that
  the public-only client does refuse this machine.

## Gaps

- **Windows: machine-wide processor use and the load average are not measured.** Go read the Windows system times; the Rust
  readers use `powershell` per process and have nothing for the whole machine. `machineCpu` and `loadAverage` are 0 there.
  Linux has both from `/proc`. Per-process memory, handles and processor time work on Windows through `powershell`.
- **Off Linux and Windows there is no open-file count** (`runnerHandles` and `encoderHandles` are 0) and no thread count.
- **`nvidia-smi` is still the only card sampler** (as in Go); with none on the machine the card and its encoder read `-1`.
- Anything that needs a browser, a runner, FFmpeg or a real core (`run`, `soak`, `chaos`, `sweep`, `frames`, `react` against a
  real game) can only be exercised on a machine that has them. The checks that don't need them are in the table below.

## What could not be verified

No build or test was run when this was written. Read against the signatures of the crates it uses, but not compiled. The most
likely places for a first build to complain: the `tokio-tungstenite` 0.29 calls in `ws.rs` and `screen.rs` (message constructors,
`accept_async`, `connect_async`); `ureq`'s `unversioned` resolver and connector in `install.rs`; `image`'s `write_to` and
`save_with_format` in `sheet.rs`; `getrandom::fill` in `testcia.rs`; and clippy lints such as `field_reassign_with_default` on
`stream::Options` (it has private fields, so it should not fire). The new package is the only change in `Cargo.lock`: every
dependency was already locked.

## Tests

`cargo test -p wittyplay-probe`: 126 tests. They play no sound, start no browser, use no real game and never touch port 9797.
The Go had no tests, so every test here is new.

| Area | Tests |
|---|---|
| `flags.rs` | `defaults_apply_and_flags_override_them`, `a_switch_can_be_turned_off_and_flags_stop_at_double_dash`, `bad_flags_are_refused_with_a_reason`, `durations_read_as_go_writes_them` |
| `game.rs` | `presses_are_read_and_put_in_order`, `a_bad_press_is_refused_by_name`, `a_press_added_later_goes_after_those_at_the_same_time`, `input_messages_parse_as_the_runner_reads_them`, `every_button_name_is_its_own_bit`, `the_test_core_loads_with_what_was_asked`, `a_core_with_an_id_gets_its_runner_arguments`, `what_is_missing_is_said` |
| `frames.rs` | `each_line_of_the_control_file_is_an_order`, `only_whole_lines_that_are_new_are_acted_on`, `pictures_are_named_in_order_with_their_second_and_size`, `a_missing_out_folder_is_said_before_anything_starts` |
| `react.rs` | `a_changed_picture_ends_the_wait_and_a_still_one_gives_up_after_three_hundred`, `a_button_that_doesnt_exist_is_said_before_anything_starts` |
| `rig.rs` | `the_page_is_asked_what_to_measure_and_how_to_connect`, `what_a_command_adds_to_the_query_replaces_what_is_there`, `a_browser_is_started_headless_with_a_profile_of_its_own_and_the_page_last`, `a_host_and_port_are_joined_with_brackets_for_a_v6_address`, `a_udp_port_out_of_range_is_refused`, `the_page_and_its_script_are_built_in`, `what_the_page_says_each_second_reads_with_gaps_and_nulls` |
| `results.rs` | `a_page_that_leaves_things_out_or_says_null_still_reads`, `a_failure_or_nonsense_is_an_error_that_says_what`, `the_report_lists_only_what_was_measured_in_the_stage_order`, `a_connection_that_came_back_is_reported`, `the_results_line_keeps_the_pages_words_and_adds_the_servers`, `lines_are_added_to_the_end_of_a_file` |
| `soak.rs` | `the_file_has_a_column_for_every_cell_a_minute_makes`, `a_csv_line_quotes_what_needs_it`, `a_run_that_holds_steady_is_ok_and_one_that_grows_is_worse`, `the_margin_is_what_may_grow_before_it_counts`, `what_the_page_counts_is_read_as_whole_numbers_and_missing_is_zero` |
| `chaos.rs` | `a_line_says_pass_or_fail_with_the_name_padded`, `durations_read_as_a_person_would`, `the_battery_save_is_a_little_endian_count_and_a_short_file_is_none`, `a_save_survives_if_it_kept_all_but_at_most_the_last_press`, `what_the_server_child_started_is_read_from_its_first_whole_line` |
| `sweep.rs` | `a_game_that_runs_well_is_ok`, `what_is_wrong_decides_the_verdict_in_order`, `a_result_is_written_with_the_names_a_comparison_reads`, `a_clean_exit_is_one_the_session_says_was_stopped`, `a_core_without_an_id_is_named_by_its_file`, `the_new_console_option_is_added_to_what_is_there`, `buttons_are_pressed_on_the_second_after_every_fourth_and_not_in_a_resumed_game`, `exercise_steps_come_at_their_seconds_and_each_has_a_name`, `processor_use_is_a_share_of_one_thread_and_the_machine_a_share_of_all`, `decoded_pictures_are_the_lines_that_are_not_the_header` |
| `impair.rs` | `every_setting_is_read`, `nothing_given_is_a_clean_network_with_a_hundred_millisecond_queue`, `bad_settings_say_which`, `loss_is_a_percentage_that_cant_pass_everything`, `a_packet_waits_half_the_delay_each_way_plus_up_to_the_jitter`, `the_numbers_are_spread_and_repeat_from_a_seed`, `a_limited_link_spaces_packets_and_loses_what_the_queue_cant_hold`, `a_link_with_no_limit_on_its_queue_never_loses`, `only_the_servers_host_candidate_is_pointed_at_the_relay`, `a_read_is_cut_into_segments_of_the_size_tcp_sends`, `a_loss_late_in_a_burst_costs_more_than_one_early` |
| `procs.rs` | `memory_and_threads_come_from_the_status_file`, `processor_time_is_read_past_a_name_with_spaces_and_brackets`, `the_machines_time_counts_idle_and_waiting_as_idle`, `the_load_average_is_the_first_number`, `ps_time_is_read_in_each_form_it_comes_in`, `what_powershell_says_is_read_in_megabytes`, `tasklist_names_the_process_in_its_second_column`, `nothing_is_known_of_no_process`, `this_program_is_alive_and_holds_memory` |
| `stats.rs`, `gpuload.rs`, `log.rs`, `mem.rs` | `the_middle_of_a_list_is_the_upper_middle`, `means_and_largest_of_nothing_are_zero`, `lists_and_maps_print_as_go_does`; `the_drivers_two_numbers_are_read`, `a_card_that_was_never_sampled_says_so`; `the_tail_log_keeps_what_it_is_given_up_to_a_limit`, `a_tail_starts_on_a_character`; `what_one_end_sends_the_other_reads` |
| `http.rs`, `screen.rs` | `a_head_is_read_with_its_headers_in_lower_case`, `an_answer_says_how_long_it_is_and_that_it_ends`, `the_query_is_sorted_and_escaped_as_a_form_is`, `a_request_with_a_body_is_read_whole_and_answered`; `a_black_picture_is_dark_and_a_lit_middle_is_not`, `only_black_after_the_game_showed_something_counts_and_runs_are_flashes`, `the_port_is_the_first_line_of_the_file`, `the_page_is_the_listed_one_at_the_probe_address` |
| `sheet.rs` | `the_sheet_has_room_for_two_a_row_with_a_gap_all_round`, `pictures_go_left_to_right_then_down`, `a_small_picture_is_a_whole_number_of_times_larger`, `a_large_picture_is_made_smaller_to_fit_and_a_fitting_one_is_left_alone`, `a_sheet_holds_each_picture_in_its_cell_on_the_dark_background`, `a_sheet_needs_pictures_it_can_read`, `a_package_has_its_program_copied_out_and_anything_else_is_refused` |
| `install.rs` | `only_plain_web_addresses_are_followed`, `a_location_is_read_against_the_address_it_came_from`, `an_error_never_repeats_an_address`, `a_finished_core_is_moved_to_the_folder_cores_run_from`, `the_installer_stages_its_downloads_apart_from_where_cores_run`, `the_command_needs_a_folder_and_says_what_it_found`, `a_name_that_resolves_only_to_this_machine_is_not_reached`, `redirects_are_asked_about_one_at_a_time_and_a_refusal_stops_the_fetch`, `a_redirect_that_goes_round_forever_is_given_up_on` |
| `testrom.rs` | `the_cartridge_has_its_header_its_program_and_its_vectors`, `the_cartridges_program_jumps_back_to_its_own_frame_loop_and_names_its_zones`, `the_elf_is_an_sh4_executable_whose_headers_agree_with_its_body`, `every_literal_the_sh4_program_loads_is_found_where_the_instruction_says`, `the_loops_branches_land_on_the_loop_and_on_the_start`, `the_command_needs_an_output_and_a_known_console` |
| `testcia.rs` | `the_program_is_the_instructions_then_the_constants_they_load`, `every_load_finds_its_constant_and_every_branch_its_label`, `the_program_fits_the_page_it_is_given`, `the_ncch_has_its_magic_its_id_and_a_header_that_says_no_encryption`, `a_plain_package_reads_as_not_encrypted_and_its_program_copies_out`, `a_package_that_kept_its_ticket_still_reads_as_plain_because_its_bytes_say_so`, `the_package_is_laid_out_as_its_header_says`, `the_gameid_sniffer_calls_it_a_plain_3ds_package`, `the_command_writes_a_package_and_needs_a_name_to_do_it` |
| `ciainfo.rs` | `signatures_skip_by_their_kind`, `small_readers_of_bytes_say_what_they_see`, `a_plain_package_is_described_and_called_not_encrypted`, `a_package_that_kept_its_ticket_shows_the_marks_and_is_still_called_plain`, `the_hash_option_checks_each_content_against_the_table`, `a_file_that_is_not_a_package_is_said_to_be_one_and_so_is_a_missing_one` |
| `lib.rs` | `no_command_gives_the_list_and_an_unknown_one_is_named`, `every_listed_command_is_run_by_its_name` |

The writers are checked against the app's own readers: a package from `test-cia` is read by `wittyplay_core::threeds::inspect_3ds`
(plain, a package, its program copies out as an NCCH file) and by `wittyplay_gameid::sniff_bytes` (a 3DS file, not encrypted),
including the `-still-marked` variant, whose own bytes still beat its marks.
