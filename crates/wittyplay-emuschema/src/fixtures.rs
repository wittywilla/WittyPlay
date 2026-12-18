// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A few lines of each emulator's real source, at the version WittyPlay pins, copied here as test
//! data. They're credited by path; each project's licence covers its lines (named at each).

/// Source/Core/Core/Config/MainSettings.cpp
pub(crate) const DOLPHIN_MAIN: &str = r###"
#if defined(ANDROID)
constexpr bool DEFAULT_CPU_THREAD = true;
#else
constexpr bool DEFAULT_CPU_THREAD = false;
#endif
const Info<bool> MAIN_CPU_THREAD{{System::Main, "Core", "CPUThread"}, DEFAULT_CPU_THREAD};
const Info<PowerPC::CPUCore> MAIN_CPU_CORE{{System::Main, "Core", "CPUCore"},
                                           PowerPC::DefaultCPUCore()};
const Info<float> MAIN_EMULATION_SPEED{{System::Main, "Core", "EmulationSpeed"}, 1.0f};
const Info<std::string> MAIN_DUMP_PATH{{System::Main, "General", "DumpPath"}, ""};
const Info<u32> MAIN_MEM1_SIZE{{System::Main, "Core", "MEM1Size"}, Memory::MEM1_SIZE_RETAIL};
#ifdef _WIN32
const Info<std::string> MAIN_WASAPI_DEVICE{{System::Main, "DSP", "WASAPIDevice"}, "Default"};
#endif
      Info<bool>{{System::Main, "Core", "AdapterRumble3"}, true}};
"###;

/// Source/Core/Core/Config/GraphicsSettings.cpp
pub(crate) const DOLPHIN_GFX: &str = r###"
const Info<bool> GFX_WIDESCREEN_HACK{{System::GFX, "Settings", "wideScreenHack"}, false};
const Info<AspectMode> GFX_ASPECT_RATIO{{System::GFX, "Settings", "AspectRatio"}, AspectMode::Auto};
const Info<float> GFX_WIDESCREEN_HEURISTIC_WIDESCREEN_RATIO{
    {System::GFX, "Settings", "WidescreenHeuristicWidescreenRatio"}, (16 / 9.f) / (4 / 3.f)};
"###;

/// Source/Core/VideoCommon/VideoConfig.h
pub(crate) const DOLPHIN_VIDEO: &str = r###"
enum class AspectMode : int
{
  Auto,           // ~4:3 or ~16:9 (auto detected)
  ForceWide,      // ~16:9
  ForceStandard,  // ~4:3
};"###;

/// Source/Core/Core/PowerPC/PowerPC.h
pub(crate) const DOLPHIN_POWERPC: &str = r###"
enum class CPUCore
{
  Interpreter = 0,
  JIT64 = 1,
  JITARM64 = 4,
  CachedInterpreter = 5,
};"###;

/// Source/Core/Core/HW/Memmap.h
pub(crate) const DOLPHIN_MEMMAP: &str = r###"constexpr u32 MEM1_SIZE_RETAIL = 0x01800000U;"###;

/// pcsx2/Pcsx2Config.cpp
pub(crate) const PCSX2_CPP: &str = r###"
const char* Pcsx2Config::GSOptions::AspectRatioNames[(size_t)AspectRatioType::MaxCount + 1] = {
	"Stretch",
	"Auto 4:3/3:2",
	"4:3",
	nullptr};

Pcsx2Config::GSOptions::GSOptions()
{
	bitsets[0] = 0;
	PCRTCAntiBlur = true;
}

void Pcsx2Config::GSOptions::LoadSave(SettingsWrapper& wrap)
{
	SettingsWrapSection("EmuCore/GS");
	SettingsWrapBitBool(VsyncEnable);
	SettingsWrapBitBoolEx(PCRTCAntiBlur, "pcrtc_antiblur");
	SettingsWrapEnumEx(AspectRatio, "AspectRatio", AspectRatioNames);
	SettingsWrapIntEnumEx(Renderer, "Renderer");
	SettingsWrapEntryEx(UpscaleMultiplier, "upscale_multiplier");
	SettingsWrapEntry(VsyncQueueSize);
	SettingsWrapEntry(HWDumpDirectory);
	SyncToHostRefreshRate = wrap.EntryBitBool("EmuCore/GS", "SyncToHostRefreshRate", SyncToHostRefreshRate, SyncToHostRefreshRate);
}
"###;

/// pcsx2/Config.h
pub(crate) const PCSX2_H: &str = r###"
enum class GSRendererType : s8
{
	Auto = -1,
	DX11 = 3,
	OGL = 12,
	VK = 14,
};
enum class AspectRatioType : u8
{
	Stretch,
	RAuto4_3_3_2,
	R4_3,
	MaxCount
};
	struct GSOptions
	{
		static constexpr float DEFAULT_UPSCALE_MULTIPLIER = 1.0f;
		static constexpr AspectRatioType DEFAULT_ASPECT_RATIO = AspectRatioType::RAuto4_3_3_2;
		union
		{
			u64 bitsets[2];
			struct
			{
				bool
					VsyncEnable : 1,
					PCRTCAntiBlur : 1,
					SyncToHostRefreshRate : 1;
			};
		};
		int VsyncQueueSize = 2;
		AspectRatioType AspectRatio = DEFAULT_ASPECT_RATIO;
		GSRendererType Renderer = GSRendererType::Auto;
		float UpscaleMultiplier = DEFAULT_UPSCALE_MULTIPLIER;
		std::string HWDumpDirectory;
	};"###;

/// Core/Config.cpp
pub(crate) const PPSSPP_CPP: &str = r###"
static bool DefaultCodeGen() {
#if PPSSPP_ARCH(ARM) || PPSSPP_ARCH(ARM64) || PPSSPP_ARCH(X86) || PPSSPP_ARCH(AMD64)
	return true;
#else
	return false;
#endif
}
static const ConfigSetting graphicsSettings[] = {
	ConfigSetting("FrameSkip", SETTING(g_Config, iFrameSkip), 0, CfgFlag::PER_GAME),
	ConfigSetting("InternalResolution", SETTING(g_Config, iInternalResolution), 2, CfgFlag::PER_GAME | CfgFlag::REPORT),
	ConfigSetting("UberShaderVertex", SETTING(g_Config, bUberShaderVertex), &DefaultCodeGen, CfgFlag::DEFAULT),
	ConfigSetting("GraphicsBackend", SETTING(g_Config, iGPUBackend), &DefaultGPUBackend, &GPUBackendTranslator::To, &GPUBackendTranslator::From, CfgFlag::DEFAULT | CfgFlag::REPORT),
};
static const ConfigSetting soundSettings[] = {
	ConfigSetting("GlobalVolume", SETTING(g_Config, iLegacyGameVolume), VOLUME_FULL, CfgFlag::PER_GAME | CfgFlag::DONT_SAVE),
	ConfigSetting("AudioBackend", SETTING(g_Config, iAudioBackend), 0, CfgFlag::PER_GAME),
	ConfigSetting("FastForwardSpeed", SETTING(g_Config, fFastForwardSpeed), 1.0f, CfgFlag::PER_GAME),
};
static const ConfigSetting touchControlSettings[] = {
	ConfigSetting("ShowTouchCross", SETTING(g_Config.touchControlsLandscape, bShowTouchCross), true, CfgFlag::PER_GAME),
};
static const ConfigSectionMeta g_sectionMeta[] = {
	{ &g_Config, graphicsSettings, ARRAY_SIZE(graphicsSettings), "Graphics" },
	{ &g_Config, soundSettings, ARRAY_SIZE(soundSettings), "Sound" },
	{ &g_Config.touchControlsLandscape, touchControlSettings, ARRAY_SIZE(touchControlSettings), "TouchControls.Landscape", "Control" },
};"###;

/// Core/ConfigValues.h
pub(crate) const PPSSPP_VALUES: &str = r###"constexpr int VOLUME_FULL = 10;"###;

/// src/frontend/qt_sdl/Config.cpp
pub(crate) const MELONDS_CPP: &str = r###"
DefaultList<int> DefaultInts =
{
    {"Instance*.Keyboard", -1},
    {"3D.Renderer", renderer3D_Software},
    {"Instance*.Audio.Volume", 256},
};
RangeList IntRanges =
{
    {"3D.Renderer", {0, renderer3D_Max-1}},
    {"Instance*.Audio.Volume", {0, 256}},
};
DefaultList<bool> DefaultBools =
{
    {"3D.Soft.Threaded", true},
};
DefaultList<double> DefaultDoubles =
{
    {"TargetFPS", 60.0},
};
LegacyEntry LegacyFile[] =
{
    {"Key_A",      0, "Keyboard.A", true},
    {"ScreenSwap",     1, "Window0.ScreenSwap", true},
    {"BIOS9Path", 2, "DS.BIOS9Path", false},
    {"RecentROM_0", 4, "RecentROM[0]", false},
    {"", -1, "", false}
};"###;

/// src/frontend/qt_sdl/EmuInstance.h
pub(crate) const MELONDS_H: &str = r###"
enum
{
    renderer3D_Software = 0,
#ifdef OGLRENDERER_ENABLED
    renderer3D_OpenGL,
    renderer3D_OpenGLCompute,
#endif
    renderer3D_Max,
};"###;

/// core/cfg/option.cpp
pub(crate) const FLYCAST_CPP: &str = r###"
Option<bool> Widescreen("rend.WideScreen");
Option<int> AudioBufferSize("aica.BufferSize", 2822);	// 64 ms
#ifdef __APPLE__
Option<bool> DelayFrameSwapping("rend.DelayFrameSwapping", false);
#else
Option<bool> DelayFrameSwapping("rend.DelayFrameSwapping", true);
#endif
Option<int64_t> PixelBufferSize("rend.PixelBufferSize", 512_MB);
Option<float> ProfilerFrameWarningTime("Profiler.FrameWarningTime", 1.0f / 55.0f);
OptionString DNS("DNS", "dns.flyca.st", "network");
Option<int> MouseSensitivity("MouseSensitivity", 100, "input");
std::array<Option<int>, 4> CrosshairColor {
	Option<int>("rend.CrossHairColor1"),
};"###;

/// core/cfg/option.h
pub(crate) const FLYCAST_H: &str = r###"
class RendererOption : public Option<RenderType> {
public:
	RendererOption() : Option<RenderType>("pvr.rend",
#if !defined(USE_OPENGL)
			RenderType::Vulkan
#else
			RenderType::OpenGL
#endif
		) {}
};"###;

/// core/types.h
pub(crate) const FLYCAST_TYPES: &str = r###"
enum class RenderType {
	OpenGL = 0,
	OpenGL_OIT = 3,
	Vulkan = 4,
};"###;

/// config_spec.yml
pub(crate) const XEMU_SPEC: &str = r###"general:
  show_welcome:
    type: bool
    default: true
  updates:
    check:
      type: bool
      default: true
  screenshot_dir: string
  skip_boot_anim: bool
input:
  auto_bind:
    type: bool
    default: true
display:
  renderer:
    type: enum
    values: ["NULL", OPENGL, VULKAN]
    default: OPENGL
  quality:
    surface_scale:
      type: integer
      default: 1
net:
  nat:
    forward_ports:
      type: array
      items:
        host: integer
sys:
  mem_limit:
    type: enum
    values: ['64', '128']
    default: '64'
audio:
  volume_limit:
    type: number
    default: 1
"###;

/// rpcs3/Emu/system_config.h
pub(crate) const RPCS3_H: &str = r###"
struct cfg_root : cfg::node
{
	struct node_core : cfg::node
	{
		node_core(cfg::node* _this) : cfg::node(_this, "Core") {}

		cfg::_enum<ppu_decoder_type> ppu_decoder{ this, "PPU Decoder", ppu_decoder_type::llvm };
		cfg::_int<1, 8> ppu_threads{ this, "PPU Threads", 2 }; // Amount of PPU threads
		cfg::_bool ppu_debug{ this, "PPU Debug" };
		cfg::uint<0, 100'000> pad_sleep{this, "Pad handler sleep (microseconds)", 1'000, true};
	} core{ this };

	struct node_video : cfg::node
	{
		node_video(cfg::node* _this) : cfg::node(_this, "Video") {}
		cfg::_float<-32, 32> texture_lod_bias{ this, "Texture LOD Bias Addend", 0, true };
		struct node_vk : cfg::node
		{
			node_vk(cfg::node* _this) : cfg::node(_this, "Vulkan") {}
			cfg::string adapter{ this, "Adapter", "", true };
		} vk{ this };
		cfg::_bool after_vk{ this, "After Vulkan", true };
	} video{ this };

	struct node_sys : cfg::node
	{
		node_sys(cfg::node* _this) : cfg::node(_this, "System") {}
		cfg::string system_name{this, "System Name", get_random_system_name()};
	} sys{ this };
	cfg::log_entry log{ this, "Log" };
};"###;

/// rpcs3/Emu/system_config_types.h
pub(crate) const RPCS3_TYPES_H: &str = r###"
enum class ppu_decoder_type : unsigned char
{
	_static,
	llvm,
};"###;

/// rpcs3/Emu/system_config_types.cpp
pub(crate) const RPCS3_TYPES_CPP: &str = r###"
template <>
void fmt_class_string<ppu_decoder_type>::format(std::string& out, u64 arg)
{
	format_enum(out, arg, [](ppu_decoder_type type)
	{
		switch (type)
		{
		case ppu_decoder_type::_static: return "Interpreter (static)";
		case ppu_decoder_type::llvm: return "Recompiler (LLVM)";
		}

		return unknown;
	});
}"###;

/// src/config/CemuConfig.cpp
pub(crate) const CEMU_CPP: &str = r###"
void CemuConfig::Save(XMLConfigParser& parser)
{
	auto config = parser.set("content");
	config.set<bool>("permanent_storage", permanent_storage);
	config.set("mlc_path", mlc_path.GetValue().c_str());
	auto game_path_parser = config.set("GamePaths");
	for (const auto& entry : game_paths)
	{
		game_path_parser.set("Entry", entry.c_str());
	}
	auto graphic = config.set("Graphic");
	graphic.set("api", graphic_api);
	graphic.set("VSync", vsync);
	auto overlay_node = graphic.set("Overlay");
	overlay_node.set("Position", overlay.position);
	auto notification_node = graphic.set("Notification");
	notification_node.set("Position", notification.position);
	auto audio = config.set("Audio");
	audio.set("PadVolume", pad_volume);
	audio.set("TVDevice", boost::nowide::narrow(tv_device).c_str());
#if BOOST_OS_WINDOWS
	audio.set("CrashDumpWindows", crash_dump.GetValue());
#endif
}"###;

/// src/config/CemuConfig.h
pub(crate) const CEMU_H: &str = r###"
enum GraphicAPI
{
	kOpenGL = 0,
	kVulkan,
};
enum class ScreenPosition
{
	kDisabled = 0,
	kTopLeft,
};
struct CemuConfig
{
	ConfigValue<bool> permanent_storage{ true };
	ConfigValue<std::string> mlc_path{};
	ConfigValue<GraphicAPI> graphic_api{ kVulkan };
	ConfigValue<int> vsync{ 0 }; // 0 = off
	struct
	{
		ScreenPosition position = ScreenPosition::kDisabled;
	} overlay{};
	struct
	{
		ScreenPosition position = ScreenPosition::kTopLeft;
	} notification{};
	sint32 tv_volume = 50, pad_volume = 0, input_volume = 50;
	std::wstring tv_device{ L"default" }, pad_device, input_device;
};"###;

/// src/Ryujinx/Systems/Configuration/ConfigurationFileFormat.cs
pub(crate) const RYUJINX_FORMAT: &str = r###"
    public class ConfigurationFileFormat
    {
        public const int CurrentVersion = 70;
        public int Version { get; set; }
        /// <summary>
        /// Enables or disables logging to a file on disk
        /// </summary>
        public bool EnableFileLog { get; set; }
        public int ResScale { get; set; }
        public float MaxAnisotropy { get; set; }
        public AspectRatio AspectRatio { get; set; }
        public string GraphicsShadersDumpPath { get; set; }
        public string SystemTimeZone { get; set; }
        public bool MatchSystemTime { get; set; }
        public bool EnableVsync { get; set; }
        public VSyncMode VSyncMode { get; set; }
        public bool EnableMacroHLE { get; set; }
        public long TickScalar { get; set; }
        public MemoryConfiguration DramSize { get; set; }
        public bool ShowTitleBar { get; set; }
        public GuiColumns GuiColumns { get; set; }
        public List<string> GameDirs { get; set; }
        public GraphicsBackend GraphicsBackend { get; set; }
        public string MultiplayerLdnPassphrase { get; set; }
    }"###;

/// src/Ryujinx/Systems/Configuration/ConfigurationState.cs
pub(crate) const RYUJINX_STATE: &str = r###"
        public ConfigurationFileFormat ToFileFormat()
        {
            ConfigurationFileFormat configurationFile = new()
            {
                Version = ConfigurationFileFormat.CurrentVersion,
                EnableFileLog = Logger.EnableFileLog,
                ResScale = Graphics.ResScale,
                MaxAnisotropy = Graphics.MaxAnisotropy,
                AspectRatio = Graphics.AspectRatio,
                GraphicsShadersDumpPath = Graphics.ShadersDumpPath,
                SystemTimeZone = System.TimeZone,
                MatchSystemTime = System.MatchSystemTime,
                VSyncMode = Graphics.VSyncMode,
                EnableMacroHLE = Graphics.EnableMacroHLE,
                TickScalar = System.TickScalar,
                DramSize = System.DramSize,
                ShowTitleBar = ShowOldUI,
                GuiColumns = new GuiColumns
                {
                    FavColumn = UI.GuiColumns.FavColumn,
                },
                GameDirs = UI.GameDirs,
                GraphicsBackend = Graphics.GraphicsBackend,
                MultiplayerLdnPassphrase = Multiplayer.LdnPassphrase,
            };
            return configurationFile;
        }

        public void LoadDefault()
        {
            Logger.EnableFileLog.Value = true;
            Graphics.ResScale.Value = 1;
            Graphics.MaxAnisotropy.Value = -1.0f;
            Graphics.AspectRatio.Value = AspectRatio.Fixed16x9;
            Graphics.GraphicsBackend.Value = DefaultGraphicsBackend();
            Graphics.ShadersDumpPath.Value = string.Empty;
            System.TimeZone.Value = "UTC";
            ShowOldUI.Value = !OperatingSystem.IsWindows();
            Graphics.VSyncMode.Value = VSyncMode.Switch;
            Graphics.EnableMacroHLE.Value = true;
            System.DramSize.Value = MemoryConfiguration.MemoryConfiguration4GiB;
            Multiplayer.LdnPassphrase.Value = string.Empty;
        }"###;

/// src/Ryujinx.Common/Configuration/AspectRatioExtensions.cs
pub(crate) const RYUJINX_ASPECT: &str = r###"
    [JsonConverter(typeof(TypedStringEnumConverter<AspectRatio>))]
    public enum AspectRatio
    {
        Fixed4x3,
        Fixed16x9,
        Stretched,
    }"###;

/// src/Ryujinx.Common/Configuration/VSyncMode.cs
pub(crate) const RYUJINX_VSYNC: &str = r###"
    public enum VSyncMode
    {
        Switch,
        Unbounded,
        Custom
    }"###;

/// src/Ryujinx.Common/Configuration/GraphicsBackend.cs
pub(crate) const RYUJINX_BACKEND: &str = r###"
    [JsonConverter(typeof(TypedStringEnumConverter<GraphicsBackend>))]
    public enum GraphicsBackend
    {
        Vulkan,
        OpenGl,
    }"###;

/// src/Ryujinx.HLE/MemoryConfiguration.cs
pub(crate) const RYUJINX_MEMORY: &str = r###"
    public enum MemoryConfiguration
    {
        MemoryConfiguration4GiB = 0,
        MemoryConfiguration6GiB = 1,
        MemoryConfiguration4GiBAppletDev = 4,
    }"###;

/// src/common/settings.h
pub(crate) const LICHII_H: &str = r###"
struct Values {
    Linkage linkage{};
    SwitchableSetting<bool> use_multi_core{linkage, true, "use_multi_core", Category::Core};
    SwitchableSetting<std::string> audio_output_device_id{
                                                          linkage, "auto", "output_device", Category::Audio, Specialization::RuntimeList};
    Setting<bool, false> dump_audio_commands{
                                             linkage, false, "dump_audio_commands", Category::Audio, Specialization::Default, false};
    SwitchableSetting<u16, true> speed_limit{linkage,
                                             100,
                                             0,
                                             9999,
                                             "speed_limit",
                                             Category::Core,
                                             Specialization::Countable | Specialization::Percentage,
                                             true,
                                             true,
                                             &use_speed_limit};
    SwitchableSetting<CpuBackend, true> cpu_backend{linkage,
#ifdef HAS_NCE
                                                    CpuBackend::Nce,
#else
                                                    CpuBackend::Dynarmic,
#endif
                                                    CpuBackend::Dynarmic,
#ifdef HAS_NCE
                                                    CpuBackend::Nce,
#else
                                                    CpuBackend::Dynarmic,
#endif
                                                    "cpu_backend",
                                                    Category::Cpu};
    SwitchableSetting<ScalingFilter> scaling_filter{linkage,
                                                    ScalingFilter::ScaleForce,
                                                    "scaling_filter",
                                                    Category::Renderer,
                                                    Specialization::Default,
                                                    true,
                                                    true};
    SwitchableSetting<bool> airplane_mode{linkage, true, "airplane_mode", Category::Network};
    Setting<bool> use_gdbstub{linkage, false, "use_gdbstub", Category::Debugging};
    Setting<bool> use_virtual_sd{linkage, true, "use_virtual_sd", Category::DataStorage};
    Setting<bool> show_overlay{linkage, true, "show_overlay", Category::Overlay};
    InputSetting<std::array<PlayerInput, 10>> players;
};"###;

/// src/common/settings_enums.h
pub(crate) const LICHII_ENUMS: &str = r###"
#define ENUM(NAME, ...) \
    enum class NAME : u32 { __VA_ARGS__ }; \
ENUM(CpuBackend, Dynarmic, Nce);
ENUM(ScalingFilter, NearestNeighbor, Bilinear, Bicubic, Gaussian, Lanczos, ScaleForce, Fsr, Area, ZeroTangent, BSpline, Mitchell, Spline1, Mmpx, Sgsr, SgsrEdge, Fsr3);"###;

/// src/common/settings.cpp
pub(crate) const LICHII_CPP: &str = r###"
const char* TranslateCategory(Category category) {
    switch (category) {
    case Category::Audio:
        return "Audio";
    case Category::Core:
        return "Core";
    case Category::Cpu:
    case Category::CpuDebug:
        return "Cpu";
    case Category::Renderer:
        return "Renderer";
    case Category::DataStorage:
        return "Data Storage";
    case Category::Debugging:
        return "Debugging";
    case Category::Network:
        return "Network";
    case Category::Services:
        return "Services";
    case Category::Overlay:
        return "Overlay";
    }
    return "Miscellaneous";
}"###;

/// src/frontend_common/config.cpp
pub(crate) const LICHII_CONFIG: &str = r###"
    if (new_global_config) {
        BeginGroup(Settings::TranslateCategory(Settings::Category::Renderer));
        const auto seed = [this](const Settings::BasicSetting& setting, const std::string& value) {
            WriteStringSetting(setting.GetLabel(), value);
        };
        seed(Settings::values.scaling_filter, ToString(u32(Settings::ScalingFilter::Fsr3)));
        EndGroup();
    }
void Config::ReadAudioValues() {
    BeginGroup(Settings::TranslateCategory(Settings::Category::Audio));
    ReadCategory(Settings::Category::Audio);
    EndGroup();
}
void Config::ReadCoreValues() {
    BeginGroup(Settings::TranslateCategory(Settings::Category::Core));
    ReadCategory(Settings::Category::Core);
    EndGroup();
}
void Config::ReadDataStorageValues() {
    BeginGroup(Settings::TranslateCategory(Settings::Category::DataStorage));
    ReadCategory(Settings::Category::DataStorage);
    EndGroup();
}
void Config::ReadDebuggingValues() {
    BeginGroup(Settings::TranslateCategory(Settings::Category::Debugging));
    ReadCategory(Settings::Category::Debugging);
    EndGroup();
}
void Config::ReadCpuValues() {
    BeginGroup(Settings::TranslateCategory(Settings::Category::Cpu));
    ReadCategory(Settings::Category::Cpu);
    ReadCategory(Settings::Category::CpuDebug);
    EndGroup();
}
void Config::ReadRendererValues() {
    BeginGroup(Settings::TranslateCategory(Settings::Category::Renderer));
    ReadCategory(Settings::Category::Renderer);
    EndGroup();
}
void Config::ReadNetworkValues() {
    BeginGroup(Settings::TranslateCategory(Settings::Category::Services));
    ReadCategory(Settings::Category::Network);
    EndGroup();
}"###;
