# wittyplay-libretro

Port of Go `libretro/`: the loader that runs inside the sandboxed game-runner process. It opens a libretro core as a
shared library (`libloading`), answers the core's callbacks, gives it an OpenGL or Vulkan context when it asks, and
implements the `Engine` trait and its optional traits (`Discs`, `Devices`, `Options`, `Cheats`, `Output`,
`FrameFinisher`, `StateInto`, `Prober`). `crates/wittyplay-fakecore` is a small Rust `cdylib` used only by tests
(`publish = false`).

The crate allows `unsafe` at its root; every block has a `// SAFETY:` line. Every call into C goes through `ffi::call`
and `ffi::ccall`, which pass machine words (as the Go did through `purego.SyscallN`) and treat a null address as a call
that returns 0.

## Go names to Rust names

| Go | Rust |
|---|---|
| `Load(path, Paths, options, Handlers)` | `Core::load(path, Paths, BTreeMap<String,String>, Handlers) -> Result<Core, Error>` |
| `(*Core).LoadGame` | `Core::try_load_game(&str) -> Result<AvInfo, Error>` (the trait's `load_game` wraps it) |
| `Core` methods (`SystemInfo`, `Run`, `Reset`, `SaveState`, `LoadState`, `SaveRAM`, `Close`) | `Engine for Core`; the Go's host wrote into the slice `SaveRAM` returned, so `Engine::load_save_ram` is the Rust form (bounded to the core's size and `MAX_BLOB`; test `a_battery_save_goes_into_the_cores_memory`, over the memory callbacks because `wittyplay-fakecore` has no save RAM) |
| `Disc`, `ChangeDisc`; `ControllerPorts`, `SetDevice`; `Options`, `SetOption`, `OptionsChanged`; `Cheats`; `Output` | `Discs`, `Devices`, `Options`, `Cheats`, `Output` for `Core` (`devices.rs`, `options.rs`) |
| `SaveStateInto`, `ProbeDetails`, `FinishFrame` | `StateInto`, `Prober`, `FrameFinisher` for `Core` |
| `Core.Renderer()`, `Core.OptionList()` | `Core::renderer()`, `Core::option_list()` (also `Options::options`) |
| `Paths{System, Save, Assets}` | `Paths{system, save, assets}` |
| `ErrNoGPU`, `ErrNoVulkan` | `Error::NoGpu`, `Error::NoVulkan`, tested with `is_no_gpu()` / `is_no_vulkan()` (replace `errors.Is`) |
| `ProbeGPU()`, `GPUInfo` | `probe_gpu() -> Result<GpuInfo, Error>`, `GpuInfo{renderer, vendor, version, vram_mb, vulkan}` |
| `AllowVulkan`, `AllowProcessorGL`, `WantNV12`, `FixCores`, `TraceVulkan` | `allow_vulkan`, `allow_processor_gl`, `want_nv12`, `fix_cores`, `trace_vulkan` |
| `OnCoreThread(f)` | `on_core_thread(f)` (a scoped thread with a 16 MiB stack on Linux and Windows; runs in place elsewhere) |
| `callbacks` (`purego.NewCallback`) | static `extern "C"` functions in `core.rs`: `on_environment`, `on_video`, `on_audio_sample`, `on_audio_batch`, `on_input_poll`, `on_input_state`, `on_log`, `on_rumble`, `on_led`, `on_sensor_set`, `on_sensor_get` |
| `logformat.go` (`formatLog`, `canReadVarargs`, perf callbacks) | `logformat.rs` (`format_log`, `can_read_varargs`, `perf_*`) |
| `elfstack.go`, `execstack_linux.go`, `dl_*.go` | `elfstack.rs`, `execstack.rs` (Linux), `dl.rs` |
| `devices.go`, `options.go`, `sensorbar.go` | `devices.rs`, `options.rs`, `sensorbar.rs` |
| `hw.go` | `hw.rs` |
| `gl.go`, `gl_nv12.go`, `gl_darwin.go`, `gl_linux.go`, `gl_windows.go`, `gl_other.go` | `gl/mod.rs`, `gl/nv12.rs`, `gl/darwin.rs`, `gl/linux.rs`, `gl/windows.rs`, `gl/other.rs` (`GlPlatform` trait: `proc`, `make_current`, `destroy`) |
| `vk.go`, `vk_nv12.go`, `vk_shim.go`, `vk_fixes.go`, `vk_surface_*.go`, `vk_loader_*.go` | `vk/mod.rs`, `vk/nv12.rs`, `vk/shim.rs`, `vk/fixes.rs`, `vk/surface.rs` (loader and surface per OS) |
| `shaders/nv12.comp`, `nv12.spv` | the same files in `crates/wittyplay-libretro/shaders/`, embedded with `include_bytes!` |
| `pad.go`, `sensor_float.go`, `sensor_other.go`, `thread_*.go` | folded into `core.rs`, `thread.rs` |

## Public API the game runner uses

```rust
pub use wittyplay_libretro::{Core, Paths, Error, GpuInfo, probe_gpu};
pub use wittyplay_libretro::{allow_vulkan, allow_processor_gl, want_nv12, fix_cores, trace_vulkan, on_core_thread};

let core = Core::load(path, Paths { system, save, assets }, options, handlers)?; // implements Engine and the optional traits
let info = probe_gpu()?;
on_core_thread(|| { /* load, run and close the core here */ })?;
```

The runner calls the switches (`allow_*`, `want_nv12`, `fix_cores`, `trace_vulkan`) from its flags before `Core::load`.

## Go tests to Rust tests

All unit tests are in the crate (`cargo test -p wittyplay-libretro`: 44 unit tests, 1 integration test). Tests that need a
graphics card or Vulkan device skip (print "skipped" and return) when none can be made.

| Go | Rust |
|---|---|
| `TestEnvironmentAnswers` | `core::tests::environment_answers` |
| `TestCoreOptions` | `core::tests::core_options` |
| `TestCallbacksCarryArguments` | `core::tests::callbacks_carry_arguments` |
| `TestAVInfoLayout` | `core::tests::av_info_layout` |
| `TestCallbacksAreSetInTheOrderCoresExpect` | `core::tests::callbacks_are_set_in_the_order_cores_expect` |
| `TestDiscControl` | `core::tests::disc_control` |
| `TestAskingForPerfInterfaceGivesWorkingCalls` | `core::tests::asking_for_perf_interface_gives_working_calls` |
| `TestFrameTimeCallback` | `core::tests::frame_time_callback` |
| `TestControllerPorts` | `core::tests::controller_ports` |
| `TestLoadingAStateAsksItsSizeFirst` | `core::tests::loading_a_state_asks_its_size_first` |
| `TestCoreLogsKeepTheirArguments` | `logformat::tests::core_logs_keep_their_arguments` (also run on platforms that cannot read arguments, by forcing the formatter), plus `precision_width_and_floats` |
| `TestAFailedLoadSaysWhatTheCoreSaid` | `core::tests::a_failed_load_says_what_the_core_said` |
| `TestAFailedLoadSaysTheCoresMessage` | `core::tests::a_failed_load_says_the_cores_message` |
| `TestLoadRefusesWhatIsNotACore` | `core::tests::load_refuses_what_is_not_a_core` |
| `TestAGLRequestWhereNoContextCanBeMade` | `core::tests::a_gl_request_where_no_context_can_be_made` |
| `TestHardwareFrameComesBack` | `gl::tests::hardware_frame_comes_back` (skips without a card) |
| `TestProbeGPU` | `core::tests::probe_gpu_names_the_card` |
| `TestSoftwareRendererSpotted` | `gl::tests::software_renderer_spotted` |
| `TestPointerReachesCore` | `core::tests::pointer_reaches_core` |
| `TestRealGPUCore` | `core::tests::real_gpu_core` (env-gated: `WITTYPLAY_TEST_GPU_CORE`, `WITTYPLAY_TEST_GPU_ROM`) |
| `TestHardwareFrameAsNV12` | `gl::tests::hardware_frame_as_nv12` (skips without a card) |
| `TestTheNewestOptionFormatIsRead` | `options::tests::the_newest_option_format_is_read` |
| `TestTheOlderOptionFormatsAreRead` | `options::tests::the_older_option_formats_are_read` |
| `TestACoreCanHideAndShowOptions` | `options::tests::a_core_can_hide_and_show_options` |
| `TestAnOptionOnlyTakesWhatTheCoreListed` | `options::tests::an_option_only_takes_what_the_core_listed` |
| `TestAnOptionDeclaredAgainReplacesItself` | `options::tests::an_option_declared_again_replaces_itself` |
| `TestWhatACoreIsToldAboutOutput` | `options::tests::what_a_core_is_told_about_output` |
| `TestSensorsReachACore` | `core::tests::sensors_reach_a_core` |
| `TestLEDsReachTheHost` | `core::tests::leds_reach_the_host` |
| `TestSeveralFingersOnATouchScreen` | `core::tests::several_fingers_on_a_touch_screen` |
| `TestSensorDots` | `sensorbar::tests::sensor_dots` |
| `TestReadControllerInfo` | `devices::tests::read_controller_info_reads_ports_and_types` |
| `TestAnalogButton` | `devices::tests::analog_button_is_pressure_or_all_or_nothing` |
| `TestExecStackMark` | `elfstack::tests::exec_stack_mark_finds_the_flags` |
| `TestWithoutExecStackOpensARealLibrary` | `execstack::tests::without_exec_stack_opens_a_real_library` (Linux only) |
| `TestWithoutExecStackLeavesOthersAlone` | `execstack::tests::without_exec_stack_leaves_others_alone` (Linux only) |
| `TestWhatAMacGivesACoreThatAsks` | `gl::darwin::tests::what_a_mac_gives_a_core_that_asks` (macOS only) |
| `TestSurfaceTakesAnySize` | `vk::fixes::tests::surface_takes_any_size` |
| `TestVulkanLayouts` | `vk::tests::vulkan_layouts` (`size_of` / `offset_of!` against the C sizes) |
| `TestPickGPU` | `vk::tests::pick_gpu_prefers_a_card_of_its_own` |
| `TestVulkanReadBack` | `vk::tests::vulkan_read_back` (skips where Vulkan isn't offered) |
| `TestVulkanNV12` | `vk::tests::vulkan_nv12` (skips where Vulkan isn't offered) |
| (new) real shared library through the whole `Engine` path | `tests/fakecore.rs::a_real_core_loads_runs_saves_and_closes`, using `wittyplay-fakecore` |
| (new) `OnCoreThread` | `thread::tests::the_core_thread_runs_the_function_and_waits` |
| (new) perf callbacks | `logformat::tests::perf_clock_advances` |

## Parity rows

| Row | Status | Rust tests |
|---|---|---|
| PLAY-534 (graphics-card cores: Vulkan, OpenGL, processor OpenGL fallback, NV12 on the card, GPU probe) | full for the code; the GL and Vulkan tests only ran against a real card on macOS (Metal-backed OpenGL) in this port, see gaps | `gl::tests::hardware_frame_comes_back`, `gl::tests::hardware_frame_as_nv12`, `vk::tests::vulkan_read_back`, `vk::tests::vulkan_nv12`, `core::tests::probe_gpu_names_the_card` |
| PLAY-535 (rumble, motion, touch, sensors, LEDs, sensor bar) | full | `core::tests::sensors_reach_a_core`, `core::tests::leds_reach_the_host`, `core::tests::several_fingers_on_a_touch_screen`, `sensorbar::tests::sensor_dots` |
| PLAY-536 (pointer input) | full | `core::tests::pointer_reaches_core` |

## Differences from the Go, and gaps

- Callbacks: a panic inside an `extern "C"` function aborts the process (the language guarantees it since Rust 1.81).
  That is the "never unwind across the FFI boundary" answer; there is no `catch_unwind`.
- The log callback is variadic, which stable Rust cannot define. As in the Go it takes `(level, format, a0..a5)` as words
  and reads them only where `can_read_varargs()` is true (x86-64, and arm64 that is not Apple). Elsewhere (Apple arm64,
  32-bit) the format is shown unexpanded, and a core's on-screen message supplies the reason for a failed load.
  Floats are read from the words only on Windows; elsewhere `%f` and friends print `?`. A small C printf formatter is
  written in Rust.
- The sensor interface is offered on every platform. The Go offered it only on non-Windows 64-bit systems, because it
  could not return a float from a callback; a Rust `extern "C" fn` returning `f32` can.
- `save_state` and `save_ram` are capped at the protocol's `MAX_BLOB` (512 MiB), as the wire is; the Go had no cap.
- Vulkan is offered on 64-bit systems only (a run-time check), as the Go laid its structures out for 64-bit.
  Tests check the layouts against the sizes GCC gives.
- The `Core` handle keeps a raw pointer to its state and never holds a Rust reference across a call into C, so a
  callback that re-enters cannot alias it. The state of a real core is never freed (its library is never closed), as
  the Go never closed it either.
- One core per process: the callbacks find it through a global, as before; `Core::load` refuses a second.
- File errors are worded as the Go's were (`open <path>: no such file or directory`).
- Not run here: the Linux (`libEGL`, ELF stack, memfd) and Windows (WGL, Win32 hidden window, Vulkan surface) code is
  only compiled and linted (`cargo check` and `cargo clippy` for `x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc`
  are clean); its tests (Linux-only `execstack` tests, the GL and Vulkan tests on those systems) need a run on a Linux
  and a Windows machine. The Vulkan code has not run at all (no Vulkan device on the Mac it was ported on); its tests skip.
- The GL and Vulkan tests skip without a context, as the Go's did.
- Go `testcore/fakecore` (a C-built core, hand-built PE on Windows) was NOT deleted: other Go packages use it, and
  `wittyplay-cores` owns its replacement. `wittyplay-fakecore` here is a separate, small Rust fixture for this crate.
- The Go `libretro/` directory is deleted from this branch.
